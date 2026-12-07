//! Ends one process and says when it has gone (EO-493): `endProcess.ts`, ported.
//!
//! SIGTERM, then SIGKILL if it is still there after the grace, and the answer comes once the
//! process has actually exited — not once it has been asked to. "Asked to" is what EO used to
//! settle for, and on EO-487 and EO-488 it left an agent working in a worktree EO believed it had
//! finished with.
//!
//! Reaches the one pid it is given. Whatever that process started is [`crate::tree`]'s
//! (EO-494), which ends the root through this.
//!
//! `true` once the process is gone, and `false` only if it is still there after SIGKILL and a
//! second grace — a process in uninterruptible sleep, which no signal moves and nobody should
//! wait on for ever. A process that never started (no pid: the executable was not there) is gone
//! already.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::watch;

/// How long a process is given after SIGTERM before SIGKILL, unless a caller says otherwise —
/// the Claude SDK's own figure.
pub const END_PROCESS_GRACE_MS: u64 = 5_000;

/// How often a spawned child is looked at for its exit, so it is collected — and its exit heard
/// — about as soon as Node's SIGCHLD handler would.
const REAP_POLL_MS: u64 = 10;

/// The two signals the process modules send. On Windows either ends the process outright, as
/// Node's `kill` does there for any signal but 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Signal {
    Term,
    Kill,
}

impl Signal {
    /// Node's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Term => "SIGTERM",
            Self::Kill => "SIGKILL",
        }
    }
}

impl fmt::Display for Signal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// How a process exited, as Node's `exitCode` and `signalCode` say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitStatus {
    pub code: Option<i32>,
    /// `SIGTERM`, `SIGKILL`, …: the signal that ended it, by Node's name.
    pub signal: Option<String>,
}

impl ExitStatus {
    fn from_std(status: std::process::ExitStatus) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            Self {
                code: status.code(),
                signal: status.signal().map(signal_name),
            }
        }
        #[cfg(not(unix))]
        {
            Self {
                code: status.code(),
                signal: None,
            }
        }
    }
}

/// A signal number by Node's name for it (`os.constants.signals`), for the ones a process here
/// is ended by or can end itself with; any other as `SIG<n>`.
#[cfg(unix)]
fn signal_name(number: i32) -> String {
    let name = match number {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        _ => return format!("SIG{number}"),
    };
    name.to_string()
}

/// What [`end_process`] and a [`crate::ProcessTree`] need of a process: Node's `ChildProcess`,
/// narrowed (`EndableProcess` in `endProcess.ts`). [`ChildProcess`] is the real one; a test puts
/// its own in its place — a process no signal moves.
pub trait EndableProcess: Send + Sync {
    /// The pid it was started with, kept after it exits as Node keeps `child.pid`; `None` where
    /// it never started.
    fn pid(&self) -> Option<u32>;
    /// Whether it has exited (`hasExited`): never started, or its exit heard.
    fn has_exited(&self) -> bool;
    /// `child.kill(signal)`: whether the signal was sent. Never sent to a process already
    /// collected, so never to a pid reused since.
    fn kill(&self, signal: Signal) -> bool;
    /// Flips to `true` when it exits (`child.once("exit")`), and is `true` already when it has.
    fn exit_watch(&self) -> watch::Receiver<bool>;
}

/// What [`ChildProcess`] needs of a started child: tokio's `Child`, and on Windows also
/// [`crate::pipes::Child`], which [`crate::spawn_with_pipes`] starts there without tokio.
pub trait Collectable: Send + 'static {
    /// Its pid, until its exit has been collected.
    fn id(&self) -> Option<u32>;
    /// How it exited, where it has; collects it.
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    /// Ends it without waiting (Windows' only way to signal a process).
    fn start_kill(&mut self) -> std::io::Result<()>;
}

impl Collectable for tokio::process::Child {
    fn id(&self) -> Option<u32> {
        tokio::process::Child::id(self)
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        tokio::process::Child::try_wait(self)
    }

    fn start_kill(&mut self) -> std::io::Result<()> {
        tokio::process::Child::start_kill(self)
    }
}

#[cfg(windows)]
impl Collectable for crate::pipes::Child {
    fn id(&self) -> Option<u32> {
        crate::pipes::Child::id(self)
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        crate::pipes::Child::try_wait(self)
    }

    fn start_kill(&mut self) -> std::io::Result<()> {
        crate::pipes::Child::start_kill(self)
    }
}

/// A process spawned with tokio (or, on Windows, with [`crate::spawn_with_pipes`]), as Node's
/// `ChildProcess` is one: its exit heard as soon as it happens, and signals sent only while it is
/// still this process's to collect, so a pid reused after it is never reached.
pub struct ChildProcess {
    pid: Option<u32>,
    state: Mutex<State>,
    exited: watch::Sender<bool>,
}

struct State {
    child: Option<Box<dyn Collectable>>,
    status: Option<ExitStatus>,
}

impl ChildProcess {
    /// Takes `child` over: its stdio, if any is wanted, is the caller's to have taken first. Its
    /// exit is watched for from now on, on the current tokio runtime where there is one; without
    /// one it is heard whenever anything asks.
    pub fn new(child: impl Collectable) -> Arc<Self> {
        let pid = child.id();
        let process = Arc::new(Self {
            pid,
            state: Mutex::new(State {
                child: Some(Box::new(child)),
                status: None,
            }),
            exited: watch::Sender::new(false),
        });
        process.check();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let watched = Arc::downgrade(&process);
            runtime.spawn(reap(watched));
        }
        process
    }

    /// A spawn that failed: no pid, and gone already.
    pub fn not_started() -> Arc<Self> {
        Arc::new(Self {
            pid: None,
            state: Mutex::new(State {
                child: None,
                status: None,
            }),
            exited: watch::Sender::new(true),
        })
    }

    /// How it exited, once it has.
    pub fn status(&self) -> Option<ExitStatus> {
        self.check();
        self.lock().status.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Collects the child if it has exited, and says whether it has.
    fn check(&self) -> bool {
        let mut state = self.lock();
        Self::check_locked(&mut state, &self.exited)
    }

    fn check_locked(state: &mut State, exited: &watch::Sender<bool>) -> bool {
        if state.status.is_some() {
            return true;
        }
        let Some(child) = state.child.as_mut() else {
            return true;
        };
        match child.try_wait() {
            Ok(Some(status)) => {
                state.status = Some(ExitStatus::from_std(status));
                state.child = None;
                exited.send_replace(true);
                true
            }
            Ok(None) => false,
            Err(_) => {
                // No longer this process's to collect: as good as gone.
                state.child = None;
                exited.send_replace(true);
                true
            }
        }
    }
}

/// Looks at `process` until it exits or nobody holds it any more.
async fn reap(process: Weak<ChildProcess>) {
    loop {
        match process.upgrade() {
            Some(process) if !process.check() => {}
            _ => return,
        }
        tokio::time::sleep(Duration::from_millis(REAP_POLL_MS)).await;
    }
}

impl EndableProcess for ChildProcess {
    fn pid(&self) -> Option<u32> {
        self.pid
    }

    fn has_exited(&self) -> bool {
        self.pid.is_none() || self.check()
    }

    fn kill(&self, signal: Signal) -> bool {
        let mut state = self.lock();
        // Collected first if it has gone, and the lock held until the signal is sent: nothing
        // collects it in between, so its pid still names it.
        if Self::check_locked(&mut state, &self.exited) {
            return false;
        }
        #[cfg(windows)]
        {
            let _ = signal;
            state
                .child
                .as_mut()
                .is_some_and(|child| child.start_kill().is_ok())
        }
        #[cfg(not(windows))]
        {
            self.pid
                .is_some_and(|pid| crate::sys::signal(i64::from(pid), signal).is_ok())
        }
    }

    fn exit_watch(&self) -> watch::Receiver<bool> {
        self.exited.subscribe()
    }
}

/// `hasExited`.
pub fn has_exited(child: &dyn EndableProcess) -> bool {
    child.pid().is_none() || child.has_exited()
}

/// SIGTERM, the grace, SIGKILL, a second grace: whether `child` has gone.
pub async fn end_process(child: &dyn EndableProcess, grace: Duration) -> bool {
    if has_exited(child) {
        return true;
    }
    // Listened for before the first signal, so an exit that follows it at once is not missed.
    let mut exited = child.exit_watch();
    send(child, Signal::Term);
    if within(&mut exited, grace).await {
        return true;
    }
    if has_exited(child) {
        return true;
    }
    send(child, Signal::Kill);
    within(&mut exited, grace).await || has_exited(child)
}

fn send(child: &dyn EndableProcess, signal: Signal) {
    // Gone between the check and the signal: nothing to do.
    let _ = child.kill(signal);
}

/// Whether `exited` turned true within `grace`.
pub(crate) async fn within(exited: &mut watch::Receiver<bool>, grace: Duration) -> bool {
    matches!(
        tokio::time::timeout(grace, exited.wait_for(|gone| *gone)).await,
        Ok(Ok(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// What a process in uninterruptible sleep looks like from here.
    struct Unmoved {
        sent: Mutex<Vec<Signal>>,
        exited: watch::Sender<bool>,
    }

    impl EndableProcess for Unmoved {
        fn pid(&self) -> Option<u32> {
            Some(4242)
        }
        fn has_exited(&self) -> bool {
            false
        }
        fn kill(&self, signal: Signal) -> bool {
            self.sent
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(signal);
            true
        }
        fn exit_watch(&self) -> watch::Receiver<bool> {
            self.exited.subscribe()
        }
    }

    #[tokio::test]
    async fn answers_false_for_a_process_no_signal_moves_after_both_graces() {
        let unmoved = Unmoved {
            sent: Mutex::new(Vec::new()),
            exited: watch::Sender::new(false),
        };
        assert!(!end_process(&unmoved, Duration::from_millis(20)).await);
        assert_eq!(
            *unmoved.sent.lock().unwrap_or_else(PoisonError::into_inner),
            vec![Signal::Term, Signal::Kill]
        );
    }

    #[tokio::test]
    async fn settles_at_once_for_one_that_never_started() {
        let gone = ChildProcess::not_started();
        assert!(end_process(gone.as_ref(), Duration::from_secs(10)).await);
    }

    /// Exits on the first signal it is sent.
    struct Polite {
        signals: AtomicUsize,
        exited: watch::Sender<bool>,
    }

    impl EndableProcess for Polite {
        fn pid(&self) -> Option<u32> {
            Some(7)
        }
        fn has_exited(&self) -> bool {
            *self.exited.borrow()
        }
        fn kill(&self, _signal: Signal) -> bool {
            self.signals.fetch_add(1, Ordering::SeqCst);
            self.exited.send_replace(true);
            true
        }
        fn exit_watch(&self) -> watch::Receiver<bool> {
            self.exited.subscribe()
        }
    }

    #[tokio::test]
    async fn stops_at_sigterm_for_a_process_that_goes() {
        let polite = Polite {
            signals: AtomicUsize::new(0),
            exited: watch::Sender::new(false),
        };
        assert!(end_process(&polite, Duration::from_secs(10)).await);
        assert_eq!(polite.signals.load(Ordering::SeqCst), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ends_a_real_process_on_sigterm_and_escalates_for_one_that_ignores_it() {
        let spawn = |script: &str| {
            tokio::process::Command::new("/bin/sh")
                .args(["-c", script])
                .stdin(std::process::Stdio::null())
                .spawn()
        };
        let Ok(polite) = spawn("exec sleep 600") else {
            return;
        };
        let polite = ChildProcess::new(polite);
        assert!(end_process(polite.as_ref(), Duration::from_secs(2)).await);
        assert_eq!(
            polite.status().and_then(|status| status.signal),
            Some("SIGTERM".to_string())
        );

        let Ok(stubborn) = spawn("trap '' TERM; exec sleep 600") else {
            return;
        };
        let stubborn = ChildProcess::new(stubborn);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let began = std::time::Instant::now();
        assert!(end_process(stubborn.as_ref(), Duration::from_millis(150)).await);
        assert!(began.elapsed() >= Duration::from_millis(140));
        assert_eq!(
            stubborn.status().and_then(|status| status.signal),
            Some("SIGKILL".to_string())
        );
    }
}
