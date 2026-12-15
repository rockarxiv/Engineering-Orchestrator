//! An agent's process and everything it started, ended together (EO-494): the `ProcessTree` of
//! `processTree.ts`, ported.
//!
//! **Contained, where the machine allows it.** On Linux the root starts inside a cgroup of its
//! own below EO's ([`crate::cgroup::contained_launch`]); every process it ever starts is born in
//! that cgroup and stays there whatever it does to its session, its parent or its environment,
//! so the cgroup *is* the tree, and the kernel ends all of it at once (`cgroup.kill`).
//!
//! **Found, where it does not.** macOS; Windows; a Linux on cgroup v1, without a systemd
//! session, or whose cgroup is root's or read-only. There the tree is found two ways:
//!
//! - **By parentage.** The root's descendants as the process table says now, and, polled while
//!   the root lives, every descendant it has had — remembered with its start time, so one whose
//!   parent has gone is still found and a pid reused since is never mistaken for it.
//! - **By a mark.** The root is started with `EO_PROCESS_TREE=<id>` in its environment, which
//!   everything it starts inherits unless something replaces the environment on purpose.
//!
//! What finding cannot promise is a process that both replaces its environment and loses its
//! parent between two polls — the named exception approved on EO-494, which the differential
//! test holds this port to exactly as `escapingDescendants.ts`'s `owed` holds the TypeScript.
//! On Windows, whose environment is not read, a tree is found by parentage alone, a parent read
//! by creation time ([`ProcessTree`]'s `windows_members`).
//!
//! Ending it is the pinned order (EO-493), applied to the whole tree: SIGTERM to everything at
//! once; the grace; SIGKILL to whatever is left, looked for again first so a child started in the
//! meantime is not missed. The root is ended through [`crate::end_process`]. On Windows, where
//! there is no SIGTERM to be gentle with, `taskkill /T` takes the tree while the root still
//! parents it, and is waited for before anything else is done to the root.
//!
//! **The exit backstop.** The TypeScript kills every tree it has not finished ending, from
//! Node's `exit` event. A Rust process has no such event: [`ExitBackstop`], held by `main`, does
//! it when `main` returns or its thread unwinds, and [`kill_all_process_trees_sync`] is what a
//! path that calls `std::process::exit` calls first. Not a panic hook: a hook runs for every
//! panic, a tokio task's that tokio catches included, and would end every agent's tree for one
//! failed task.

use crate::cgroup::{self, Containment};
use crate::end_process::{EndableProcess, Signal, end_process, has_exited, within};
use crate::platform::Platform;
use crate::system_exe::windows_system_executable;
use crate::table::{
    ProcessRow, ProcessTable, WINDOWS_LOOK_TIMEOUT_MS, read_process_table, read_process_table_sync,
};
use crate::warn::warn;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use crate::table::TREE_MARKER_VARIABLE;

/// How often a live root's descendants are looked for, so one whose parent goes later is still
/// known.
pub const TREE_POLL_MS: u64 = 2_000;

/// How long a tree killed outright at quit is waited on before EO goes anyway.
const KILL_WAIT_MS: u64 = 1_000;

/// Between looks while a tree is being ended.
const SWEEP_MS: u64 = 50;

/// A future the seams answer with.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
/// `readProcessTable`, or a test's stand-in for it.
pub type ReadTable = Arc<dyn Fn(Option<String>) -> BoxFuture<Option<ProcessTable>> + Send + Sync>;
/// `readProcessTableSync`, or a test's stand-in for it.
pub type ReadTableSync = Arc<dyn Fn(Option<&str>) -> Option<ProcessTable> + Send + Sync>;
/// `taskkill /T /F` for a tree, settled once taskkill has finished: whether it said it did.
pub type Taskkill = Arc<dyn Fn(i64) -> BoxFuture<bool> + Send + Sync>;
/// The same, run to completion, for the exit backstop.
pub type TaskkillSync = Arc<dyn Fn(i64) + Send + Sync>;
/// How a pid other than the root's is signalled.
pub type SendSignal = Arc<dyn Fn(i64, Signal) + Send + Sync>;
/// What `until` hands each sweep to.
type EachSweep<'a> = dyn FnMut(&[ProcessRow]) + Send + 'a;

/// How the root is contained after it has been spawned.
pub type Contain = Arc<dyn Fn(u32, &str) -> Option<Containment> + Send + Sync>;

/// How the root is contained, where the caller did not contain it before it ran.
#[derive(Clone, Default)]
pub enum ContainWith {
    /// [`cgroup::contain`].
    #[default]
    Default,
    /// Not at all — a test of finding where containment is the default.
    Off,
    With(Contain),
}

/// `ProcessTreeOptions`: the seams, for a test of one platform's ending on another.
#[derive(Clone, Default)]
pub struct ProcessTreeOptions {
    /// How often a live root's descendants are looked for, where the tree is not contained.
    pub poll_ms: Option<u64>,
    pub platform: Option<Platform>,
    pub read_table: Option<ReadTable>,
    pub read_table_sync: Option<ReadTableSync>,
    pub taskkill: Option<Taskkill>,
    pub taskkill_sync: Option<TaskkillSync>,
    pub signal: Option<SendSignal>,
    pub contain: ContainWith,
    /// The cgroup the root was started in ([`cgroup::contained_launch`]): `Some(None)` when that
    /// could not be done. Given, it is the tree's containment and nothing is moved afterwards.
    pub containment: Option<Option<Containment>>,
    /// Windows: a time no later than the root's creation, as a FILETIME. Defaults to a second
    /// before the tree was made.
    pub born_after: Option<i128>,
}

/// A Windows FILETIME — 100ns ticks since 1601 — for a time in epoch milliseconds.
pub fn file_time(ms: i128) -> i128 {
    (ms + 11_644_473_600_000) * 10_000
}

/// `Date.now()`.
fn now_ms() -> i128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i128::try_from(elapsed.as_millis()).unwrap_or(0))
        .unwrap_or(0)
}

/// `BigInt(start)`, 0 where that would throw.
fn ticks(start: &str) -> i128 {
    let text = crate::table::js_trim(start);
    if text.is_empty() {
        return 0;
    }
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let radix = |prefix: &str| {
        digits
            .strip_prefix(prefix)
            .or_else(|| digits.strip_prefix(&prefix.to_uppercase()))
    };
    let parsed = if let Some(hex) = radix("0x").filter(|_| !negative) {
        i128::from_str_radix(hex, 16).ok()
    } else if let Some(octal) = radix("0o").filter(|_| !negative) {
        i128::from_str_radix(octal, 8).ok()
    } else if let Some(binary) = radix("0b").filter(|_| !negative) {
        i128::from_str_radix(binary, 2).ok()
    } else if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        digits
            .parse::<i128>()
            .ok()
            .map(|value| if negative { -value } else { value })
    } else {
        None
    };
    parsed.unwrap_or(0)
}

/// Every descendant seen so far: pid → start, in the order first seen.
#[derive(Debug, Default)]
struct Known {
    order: Vec<i64>,
    starts: HashMap<i64, String>,
}

impl Known {
    fn set(&mut self, pid: i64, start: String) {
        if self.starts.insert(pid, start).is_none() {
            self.order.push(pid);
        }
    }

    fn entries(&self) -> Vec<(i64, String)> {
        self.order
            .iter()
            .filter_map(|pid| self.starts.get(pid).map(|start| (*pid, start.clone())))
            .collect()
    }
}

/// pid → row, in the order first found, as a JavaScript `Map` is.
#[derive(Default)]
struct Found {
    order: Vec<i64>,
    rows: HashMap<i64, ProcessRow>,
}

impl Found {
    fn set(&mut self, row: ProcessRow) {
        let pid = row.pid;
        if self.rows.insert(pid, row).is_none() {
            self.order.push(pid);
        }
    }

    fn into_rows(mut self) -> Vec<ProcessRow> {
        self.order
            .iter()
            .filter_map(|pid| self.rows.remove(pid))
            .collect()
    }
}

/// Every tree not yet ended, for the quit path.
static LIVE: Mutex<Vec<Arc<ProcessTree>>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn live() -> std::sync::MutexGuard<'static, Vec<Arc<ProcessTree>>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct ProcessTree {
    id: u64,
    root: Arc<dyn EndableProcess>,
    marker: String,
    known: Mutex<Known>,
    platform: Platform,
    read_table: ReadTable,
    read_table_sync: ReadTableSync,
    taskkill: Taskkill,
    taskkill_sync: TaskkillSync,
    send: SendSignal,
    /// The root's cgroup, where it has one: every process of the tree, whatever it did to be
    /// found.
    containment: Option<Containment>,
    born_after: i128,
    /// Held while a look started by `refresh` is under way, so a second waits for it.
    polling: tokio::sync::Mutex<()>,
    timer: Mutex<Option<tokio::task::AbortHandle>>,
}

impl ProcessTree {
    /// `root` is the process handle, not its pid: it is ended through its own `kill`, so a
    /// caller's seam on it still holds, and its own word on whether it has exited is what says
    /// whether its pid still names it.
    ///
    /// Made the moment the root is spawned, before anything else, on a tokio runtime: that is
    /// when a root not started inside its cgroup is moved into one, and the polling and the look
    /// at what a root that went on its own left behind are started on it.
    pub fn new(
        root: Arc<dyn EndableProcess>,
        marker: &str,
        options: ProcessTreeOptions,
    ) -> Arc<Self> {
        let platform = options.platform.unwrap_or_else(Platform::current);
        let contain: Option<Contain> = match options.contain {
            ContainWith::Default => Some(Arc::new(cgroup::contain)),
            ContainWith::Off => None,
            ContainWith::With(contain) => Some(contain),
        };
        let containment = match options.containment {
            Some(given) => given,
            None => match (contain, root.pid()) {
                (Some(contain), Some(pid))
                    if !has_exited(root.as_ref()) && platform == Platform::Linux =>
                {
                    contain(pid, &format!("eo-tree-{marker}"))
                }
                _ => None,
            },
        };
        let tree = Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            root,
            marker: marker.to_string(),
            known: Mutex::new(Known::default()),
            platform,
            read_table: options.read_table.unwrap_or_else(default_read_table),
            read_table_sync: options
                .read_table_sync
                .unwrap_or_else(|| Arc::new(read_process_table_sync)),
            taskkill: options.taskkill.unwrap_or_else(|| {
                Arc::new(|pid| -> BoxFuture<bool> { Box::pin(taskkill_tree(pid)) })
            }),
            taskkill_sync: options
                .taskkill_sync
                .unwrap_or_else(|| Arc::new(taskkill_tree_sync)),
            send: options.signal.unwrap_or_else(|| Arc::new(signal)),
            containment,
            born_after: options
                .born_after
                .unwrap_or_else(|| file_time(now_ms() - 1_000)),
            polling: tokio::sync::Mutex::new(()),
            timer: Mutex::new(None),
        });
        live().push(Arc::clone(&tree));
        if tree.root.pid().is_none() {
            return tree;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return tree;
        };
        // Polled only where it is the tree's memory: a contained tree has the kernel's, and
        // Windows' table is a PowerShell start.
        if tree.containment.is_none() && tree.platform != Platform::Win32 {
            let every = Duration::from_millis(options.poll_ms.unwrap_or(TREE_POLL_MS).max(1));
            let watched = Arc::downgrade(&tree);
            let task = runtime.spawn(poll(watched, every));
            *tree.timer.lock().unwrap_or_else(PoisonError::into_inner) = Some(task.abort_handle());
        }
        // What a root that went on its own left behind is looked at once: nothing, and the tree
        // is done with; something, and it waits for `end`, which every caller reaches.
        let mut exited = tree.root.exit_watch();
        let watched = Arc::downgrade(&tree);
        runtime.spawn(async move {
            if exited.wait_for(|gone| *gone).await.is_err() {
                return;
            }
            let Some(tree) = watched.upgrade() else {
                return;
            };
            if tree.sweep().await.is_empty() {
                tree.finished();
            }
        });
        tree
    }

    /// A fresh mark, for a process about to be started as a tree's root.
    pub fn new_marker() -> String {
        uuid::Uuid::now_v7().to_string()
    }

    /// What the root was started with in `EO_PROCESS_TREE`.
    pub fn marker(&self) -> &str {
        &self.marker
    }

    /// Whether the tree is contained (a cgroup of its own), rather than found.
    pub fn contained(&self) -> bool {
        self.containment.is_some()
    }

    /// The tree's cgroup, where it has one.
    pub fn containment(&self) -> Option<&Containment> {
        self.containment.as_ref()
    }

    fn root_pid(&self) -> Option<i64> {
        self.root.pid().map(i64::from)
    }

    /// Looks for the root's descendants now, and remembers them — what a caller does before it
    /// lets the root go on its own, so its children are still known once it has. Nothing to do
    /// for a contained tree.
    pub async fn refresh(&self) {
        if self.containment.is_some() {
            return;
        }
        // Windows never re-points a parent pid, so what a root that has gone left behind is
        // still found by its pid at the next look: a look now would only cost a PowerShell
        // start.
        if self.platform == Platform::Win32 && has_exited(self.root.as_ref()) {
            return;
        }
        // One look at a time: a caller that arrives while one is under way waits for that one.
        let Ok(_looking) = self.polling.try_lock() else {
            let _waited = self.polling.lock().await;
            return;
        };
        if let Some(table) = (self.read_table)(None).await {
            let members = self.members(&table);
            self.remember(&members);
        }
    }

    /// Ends the root and everything it started: SIGTERM to all of it, the grace, SIGKILL to what
    /// is left. Settles once all of it has gone.
    ///
    /// Answers the pids still there after SIGKILL and its grace — the root first if it is one —
    /// and an empty list when the tree is gone. Never fails: what a survivor means is the
    /// caller's to say.
    pub async fn end(&self, grace: Duration) -> Vec<i64> {
        if self.platform == Platform::Win32 {
            return self.end_on_windows(grace).await;
        }
        let root_pid = self.root_pid();
        let began = Instant::now();
        let mut signalled: HashSet<i64> = HashSet::new();
        let send = Arc::clone(&self.send);
        let mut term = |rows: &[ProcessRow]| {
            for row in rows {
                if signalled.insert(row.pid) {
                    send(row.pid, Signal::Term);
                }
            }
        };
        // Found before the root is signalled: once it has gone, its children belong to
        // somebody else.
        term(&self.sweep().await);
        let (root_gone, _) = tokio::join!(
            end_process(self.root.as_ref(), grace),
            self.until(began + grace, Some(&mut term))
        );

        let mut left = self.sweep().await;
        let deadline = Instant::now() + grace;
        while !left.is_empty() {
            // The kernel's kill reaches the root too, so only once the root has gone the
            // ordinary way: a root no signal moves is reported as one, and `cgroup.kill` is a
            // signal like any other.
            if root_gone && let Some(containment) = &self.containment {
                containment.kill();
            }
            for row in &left {
                (self.send)(row.pid, Signal::Kill);
            }
            left = self
                .until(
                    (Instant::now() + Duration::from_millis(250)).min(deadline),
                    None,
                )
                .await;
            if Instant::now() >= deadline {
                break;
            }
        }

        if root_gone && left.is_empty() {
            self.finished();
        }
        survivors(root_gone, root_pid, &left)
    }

    /// Windows, in the order that works there: the tree is found; `taskkill /T` takes it while
    /// the root still parents it, and is waited for to finish; only then is the root ended and
    /// confirmed gone; and what is left of the tree is ended one by one and looked for again.
    /// Nothing is let go of until the table says the tree has gone.
    ///
    /// Only what a look *after* taskkill still finds is signalled: a descendant taskkill ended
    /// may have had its pid given to somebody else by then. What a look finds is signalled
    /// before the grace is consulted: a look is a PowerShell start, which on a busy machine can
    /// take longer than the whole grace.
    async fn end_on_windows(&self, grace: Duration) -> Vec<i64> {
        let root_pid = self.root_pid();
        // Looked at for its memory, too: the sweep remembers who each descendant is, creation
        // time and all, while the root still parents them.
        let mut left = self.sweep().await;
        let walked = match root_pid {
            Some(pid) if !has_exited(self.root.as_ref()) => {
                if !(self.taskkill)(pid).await {
                    warn(&format!(
                        "[eo] taskkill could not end the tree of {pid}; ending what is left of it one by one"
                    ));
                }
                true
            }
            _ => false,
        };
        let root_gone = end_process(self.root.as_ref(), grace).await;
        if walked {
            left = self.sweep().await;
        }
        let deadline = Instant::now() + grace;
        while !left.is_empty() {
            for row in &left {
                (self.send)(row.pid, Signal::Kill);
            }
            tokio::time::sleep(Duration::from_millis(SWEEP_MS)).await;
            left = self.sweep().await;
            if Instant::now() >= deadline {
                break;
            }
        }
        if root_gone && left.is_empty() {
            self.finished();
        }
        survivors(root_gone, root_pid, &left)
    }

    /// Everything, SIGKILL, now — for a process on its way out, which has already given every
    /// turn its own chance to end ([`end_all_process_trees`]).
    ///
    /// Whatever the first look finds is signalled however long the look took, and the wait for
    /// it to go is counted from then. A tree with anything still there afterwards stays EO's —
    /// the exit backstop's to kill — rather than being let go of as if it had ended.
    pub async fn kill(&self) {
        // Looked for before the root goes, as in `end`.
        let found = self.sweep().await;
        if self.platform == Platform::Win32 {
            if let Some(pid) = self.root_pid()
                && !has_exited(self.root.as_ref())
            {
                (self.taskkill)(pid).await;
            }
        } else if let Some(containment) = &self.containment {
            containment.kill();
        }
        if !has_exited(self.root.as_ref()) {
            let _ = self.root.kill(Signal::Kill);
        }
        // Signalled only as who they still are. On Windows, after an awaited taskkill, that is a
        // fresh look; elsewhere the first look is checked pid by pid against the start time it
        // saw, so a slow look whose pids have since been reused signals none of the strangers.
        let targets = if self.platform == Platform::Win32 {
            self.sweep().await
        } else {
            found
                .into_iter()
                .filter(|row| self.still_the_same(row))
                .collect()
        };
        for row in &targets {
            (self.send)(row.pid, Signal::Kill);
        }
        let deadline = Instant::now() + Duration::from_millis(KILL_WAIT_MS);
        let mut left = self.sweep().await;
        while !left.is_empty() && Instant::now() < deadline {
            if let Some(containment) = &self.containment {
                containment.kill();
            }
            for row in &left {
                (self.send)(row.pid, Signal::Kill);
            }
            tokio::time::sleep(Duration::from_millis(SWEEP_MS)).await;
            left = self.sweep().await;
        }
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(100));
        let root_gone = exit_within(self.root.as_ref(), wait).await;
        if root_gone && left.is_empty() {
            self.finished();
        }
    }

    /// `kill`, synchronously and without waiting, for a process on its way out.
    pub fn kill_sync(&self) {
        if self.platform == Platform::Win32 {
            // Synchronous, so it has finished before the root is touched.
            if let Some(pid) = self.root_pid()
                && !has_exited(self.root.as_ref())
            {
                (self.taskkill_sync)(pid);
            }
        } else if let Some(containment) = &self.containment {
            containment.kill();
            for pid in containment.pids() {
                (self.send)(pid, Signal::Kill);
            }
        }
        // What is left, as a fresh look says it is: a remembered descendant is signalled only
        // while its pid still names it — on Windows the creation time says so, never the pid
        // alone.
        if let Some(table) = (self.read_table_sync)(Some(&self.marker)) {
            for row in self.members(&table) {
                (self.send)(row.pid, Signal::Kill);
            }
        }
        if !has_exited(self.root.as_ref()) {
            let _ = self.root.kill(Signal::Kill);
        }
        // The kernel's kill is under way, not done: a moment for the cgroup to empty, so it can
        // be taken away — bounded, because this is a process on its way out. One still occupied
        // is left for EO's own cgroup to take with it.
        if let Some(containment) = &self.containment {
            let deadline = Instant::now() + Duration::from_millis(200);
            while !containment.pids().is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.finished();
    }

    /// Stops watching. The tree is no longer EO's to end.
    pub fn dispose(&self) {
        if let Some(timer) = self
            .timer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            timer.abort();
        }
        live().retain(|tree| tree.id != self.id);
    }

    /// Done with: the cgroup taken away, once empty, and the watching stopped.
    fn finished(&self) {
        if let Some(containment) = &self.containment {
            containment.remove();
        }
        self.dispose();
    }

    /// What of the tree is alive now — its cgroup, its parentage, its mark — remembered as it
    /// goes. Public for the differential test, which compares it across the two
    /// implementations; nothing else needs it.
    pub async fn sweep(&self) -> Vec<ProcessRow> {
        let table = (self.read_table)(Some(self.marker.clone())).await;
        let mut members = table
            .as_ref()
            .map(|table| self.members(table))
            .unwrap_or_default();
        self.remember(&members);
        let Some(containment) = &self.containment else {
            return members;
        };
        let mut found: HashSet<i64> = members.iter().map(|row| row.pid).collect();
        let own = i64::from(std::process::id());
        for pid in containment.pids() {
            if found.contains(&pid) || Some(pid) == self.root_pid() || pid == own {
                continue;
            }
            found.insert(pid);
            members.push(
                table
                    .as_ref()
                    .and_then(|table| table.get(pid).cloned())
                    .unwrap_or(ProcessRow {
                        pid,
                        ppid: 0,
                        start: String::new(),
                        zombie: false,
                    }),
            );
        }
        members
    }

    /// Sweeps until nothing is left or `deadline`, handing each sweep to `each`. What is left at
    /// the end.
    async fn until(
        &self,
        deadline: Instant,
        mut each: Option<&mut EachSweep<'_>>,
    ) -> Vec<ProcessRow> {
        loop {
            let left = self.sweep().await;
            if let Some(each) = each.as_mut() {
                each(&left);
            }
            let now = Instant::now();
            if left.is_empty() || now >= deadline {
                return left;
            }
            let pause =
                Duration::from_millis(SWEEP_MS).min(deadline.saturating_duration_since(now));
            tokio::time::sleep(pause).await;
        }
    }

    /// The root's descendants in `table`, every remembered one still the same process, and every
    /// marked one — and theirs. Never the root itself, nor this process.
    fn members(&self, table: &ProcessTable) -> Vec<ProcessRow> {
        if self.platform == Platform::Win32 {
            return self.windows_members(table);
        }
        let root_pid = self.root_pid();
        let own = i64::from(std::process::id());
        let mut seeds: Vec<i64> = Vec::new();
        // Not yet collected, so its pid still names it.
        if let Some(pid) = root_pid
            && !has_exited(self.root.as_ref())
        {
            seeds.push(pid);
        }
        for (pid, start) in self.known_entries() {
            if table.get(pid).is_some_and(|row| row.start == start) {
                seeds.push(pid);
            }
        }
        seeds.extend(table.marked());

        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        for row in table.rows() {
            children.entry(row.ppid).or_default().push(row.pid);
        }
        let mut found = Found::default();
        let mut queue = seeds;
        let mut seen = HashSet::new();
        while let Some(pid) = queue.pop() {
            if !seen.insert(pid) {
                continue;
            }
            if let Some(row) = table.get(pid)
                && !row.zombie
                && Some(pid) != root_pid
                && pid != own
                && pid > 1
            {
                found.set(row.clone());
            }
            if let Some(below) = children.get(&pid) {
                queue.extend(below);
            }
        }
        found.into_rows()
    }

    /// The same on Windows, where a parent pid is never re-pointed: a process is a parent's
    /// child if it names the parent's pid and was created no earlier than the parent was — and,
    /// where the pid has since been taken by somebody else, before that somebody was. So the
    /// root's children are still its children once it has gone, and so are those of every
    /// descendant once seen, gone or not; a stranger who inherited a pid is never mistaken for
    /// the process that had it.
    fn windows_members(&self, table: &ProcessTable) -> Vec<ProcessRow> {
        let root_pid = self.root_pid();
        let own = i64::from(std::process::id());
        let mut children: HashMap<i64, Vec<&ProcessRow>> = HashMap::new();
        for row in table.rows() {
            children.entry(row.ppid).or_default().push(row);
        }
        let mut queue: Vec<(i64, i128)> = Vec::new();
        if let Some(pid) = root_pid {
            let row = table.get(pid);
            let from = match row {
                Some(row) if !has_exited(self.root.as_ref()) => ticks(&row.start),
                _ => self.born_after,
            };
            queue.push((pid, from));
        }
        let mut found = Found::default();
        for (pid, start) in self.known_entries() {
            if let Some(row) = table.get(pid)
                && row.start == start
                && pid != own
            {
                found.set(row.clone());
            }
            queue.push((pid, ticks(&start)));
        }
        let mut seen: HashSet<(i64, i128)> = HashSet::new();
        while let Some((pid, start)) = queue.pop() {
            if !seen.insert((pid, start)) {
                continue;
            }
            let holder = table.get(pid);
            let taken = holder.is_some_and(|holder| ticks(&holder.start) != start);
            for row in children.get(&pid).map(Vec::as_slice).unwrap_or_default() {
                let born = ticks(&row.start);
                if born < start
                    || (taken && holder.is_some_and(|holder| born >= ticks(&holder.start)))
                {
                    continue;
                }
                if Some(row.pid) == root_pid || row.pid == own || row.pid <= 4 {
                    continue;
                }
                found.set((*row).clone());
                queue.push((row.pid, born));
            }
        }
        found.into_rows()
    }

    /// Whether `row`'s pid still names the process that row saw: on Linux, its start time read
    /// again. Elsewhere, and for a row with no start, the look it came from is all there is.
    fn still_the_same(&self, row: &ProcessRow) -> bool {
        if self.platform != Platform::Linux || row.start.is_empty() {
            return true;
        }
        crate::table::linux_start(row.pid).is_some_and(|start| start == row.start)
    }

    fn known_entries(&self) -> Vec<(i64, String)> {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries()
    }

    fn remember(&self, rows: &[ProcessRow]) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        for row in rows {
            if !row.start.is_empty() {
                known.set(row.pid, row.start.clone());
            }
        }
    }

    /// Seam for tests: a descendant remembered as `start`, as a poll would have.
    pub fn remember_for_test(&self, pid: i64, start: &str) {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set(pid, start.to_string());
    }
}

/// The root first if it did not go, then what was left.
fn survivors(root_gone: bool, root_pid: Option<i64>, left: &[ProcessRow]) -> Vec<i64> {
    let mut pids: Vec<i64> = match root_pid {
        Some(pid) if !root_gone => vec![pid],
        _ => Vec::new(),
    };
    pids.extend(left.iter().map(|row| row.pid));
    pids
}

/// The poll: `setInterval(() => void this.refresh(), pollMs)`, for as long as the tree is held.
async fn poll(tree: Weak<ProcessTree>, every: Duration) {
    let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        let Some(tree) = tree.upgrade() else {
            return;
        };
        tree.refresh().await;
    }
}

fn default_read_table() -> ReadTable {
    Arc::new(
        |marker: Option<String>| -> BoxFuture<Option<ProcessTable>> {
            Box::pin(async move { read_process_table(marker.as_deref()).await })
        },
    )
}

/// `process.kill(pid, name)`: gone, or not ours to signal, is nothing to do.
fn signal(pid: i64, name: Signal) {
    let _ = crate::sys::signal(pid, name);
}

/// Whether `child` has exited, waiting up to `wait` for it.
async fn exit_within(child: &dyn EndableProcess, wait: Duration) -> bool {
    if has_exited(child) {
        return true;
    }
    let mut exited = child.exit_watch();
    within(&mut exited, wait).await || has_exited(child)
}

/// `taskkill /T /F` for a tree, by its System32 path, settled once taskkill itself has
/// finished: whether it said it did.
pub async fn taskkill_tree(pid: i64) -> bool {
    let mut command = tokio::process::Command::new(windows_system_executable("taskkill.exe", None));
    command
        .args(["/pid", &pid.to_string(), "/T", "/F"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    crate::sys::hide_window(&mut command);
    let Ok(child) = command.spawn() else {
        return false;
    };
    let mut child = child;
    matches!(
        tokio::time::timeout(
            Duration::from_millis(WINDOWS_LOOK_TIMEOUT_MS),
            child.wait()
        )
        .await,
        Ok(Ok(status)) if status.success()
    )
}

/// The same, run to completion: gone already, or nothing more can be done this late.
pub fn taskkill_tree_sync(pid: i64) {
    let mut command = std::process::Command::new(windows_system_executable("taskkill.exe", None));
    command
        .args(["/pid", &pid.to_string(), "/T", "/F"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::sys::hide_window_std(&mut command);
    let _ = crate::run_command::output_within(
        command,
        Some(Duration::from_millis(WINDOWS_LOOK_TIMEOUT_MS)),
    );
}

/// Every tree EO has not finished ending, ended outright — the quit path's last word, once every
/// run has had its own chance (EO-494).
pub async fn end_all_process_trees() {
    let trees: Vec<Arc<ProcessTree>> = live().clone();
    let mut ending = tokio::task::JoinSet::new();
    for tree in trees {
        ending.spawn(async move { tree.kill().await });
    }
    while ending.join_next().await.is_some() {}
}

/// How many trees are still EO's to end.
pub fn live_process_trees() -> usize {
    live().len()
}

/// The backstop beneath [`end_all_process_trees`]: whatever is still being watched, killed
/// synchronously, as the TypeScript does from Node's `exit`.
pub fn kill_all_process_trees_sync() {
    let trees: Vec<Arc<ProcessTree>> = live().clone();
    for tree in trees {
        tree.kill_sync();
    }
}

/// Held by `main`: when it is dropped — `main` returning, or its thread unwinding — every tree
/// not yet ended is killed ([`kill_all_process_trees_sync`]).
#[must_use = "the backstop runs when this is dropped"]
pub struct ExitBackstop(());

impl ExitBackstop {
    pub fn new() -> Self {
        Self(())
    }
}

impl Default for ExitBackstop {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ExitBackstop {
    fn drop(&mut self) {
        kill_all_process_trees_sync();
    }
}

#[cfg(test)]
mod tests;
