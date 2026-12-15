//! `processTree.test.ts`'s cases that need no real tree — Windows' order, held on any platform,
//! and the seams of the POSIX ending — with the same stand-ins: the root, the table, taskkill
//! and the signals are fakes, and what is under test is the sequence. The real trees are held by
//! `processRust.test.ts`, against the TypeScript.

use super::*;
use std::sync::atomic::AtomicBool;
use tokio::sync::watch;

const ROOT: i64 = 7_001;
const CHILD: i64 = 7_002;

/// A root whose life the test decides.
struct FakeRoot {
    pid: u32,
    alive: AtomicBool,
    exited: watch::Sender<bool>,
    events: Arc<Mutex<Vec<String>>>,
}

impl FakeRoot {
    fn new(pid: i64, events: Arc<Mutex<Vec<String>>>) -> Arc<Self> {
        Arc::new(Self {
            pid: u32::try_from(pid).unwrap_or(0),
            alive: AtomicBool::new(true),
            exited: watch::Sender::new(false),
            events,
        })
    }

    fn exit(&self) {
        self.alive.store(false, Ordering::SeqCst);
        self.exited.send_replace(true);
    }
}

impl EndableProcess for FakeRoot {
    fn pid(&self) -> Option<u32> {
        Some(self.pid)
    }
    fn has_exited(&self) -> bool {
        !self.alive.load(Ordering::SeqCst)
    }
    fn kill(&self, signal: Signal) -> bool {
        push(&self.events, format!("root {signal}"));
        true
    }
    fn exit_watch(&self) -> watch::Receiver<bool> {
        self.exited.subscribe()
    }
}

fn push(events: &Arc<Mutex<Vec<String>>>, event: String) {
    events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(event);
}

fn read(events: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn row(pid: i64, ppid: i64, start: &str) -> ProcessRow {
    ProcessRow {
        pid,
        ppid,
        start: start.to_string(),
        zombie: false,
    }
}

fn table(rows: Vec<ProcessRow>) -> ProcessTable {
    let mut table = ProcessTable::default();
    for row in rows {
        table.insert(row);
    }
    table
}

/// Trees are process-wide; each case counts only its own.
fn is_live(tree: &Arc<ProcessTree>) -> bool {
    live().iter().any(|other| other.id == tree.id)
}

struct Windows {
    tree: Arc<ProcessTree>,
    events: Arc<Mutex<Vec<String>>>,
}

/// `childReplaced`: taskkill ends the child, and by the time anything looks again its pid
/// belongs to a stranger — created later, parented elsewhere.
fn windows(taskkill_says: bool, child_survives: bool, child_replaced: bool) -> Windows {
    let events = Arc::new(Mutex::new(Vec::new()));
    let root = FakeRoot::new(ROOT, Arc::clone(&events));
    let child_alive = Arc::new(AtomicBool::new(true));
    let replaced = Arc::new(AtomicBool::new(false));
    let read_table: ReadTable = {
        let root = Arc::clone(&root);
        let child_alive = Arc::clone(&child_alive);
        let replaced = Arc::clone(&replaced);
        Arc::new(move |_| -> BoxFuture<Option<ProcessTable>> {
            let mut rows = Vec::new();
            if !root.has_exited() {
                rows.push(row(ROOT, 1, "10"));
            }
            if child_alive.load(Ordering::SeqCst) {
                rows.push(row(CHILD, ROOT, "20"));
            }
            if replaced.load(Ordering::SeqCst) {
                rows.push(row(CHILD, 999, "30"));
            }
            let table = table(rows);
            Box::pin(async move { Some(table) })
        })
    };
    let taskkill: Taskkill = {
        let root = Arc::clone(&root);
        let events = Arc::clone(&events);
        Arc::new(move |pid| -> BoxFuture<bool> {
            let root = Arc::clone(&root);
            let events = Arc::clone(&events);
            let child_alive = Arc::clone(&child_alive);
            let replaced = Arc::clone(&replaced);
            Box::pin(async move {
                push(&events, format!("taskkill {pid} started"));
                // Long enough that a root killed alongside it, rather than after, would be dead
                // before taskkill had walked its tree.
                tokio::time::sleep(Duration::from_millis(30)).await;
                push(&events, format!("taskkill {pid} finished"));
                if !child_survives {
                    child_alive.store(false, Ordering::SeqCst);
                }
                if child_replaced {
                    replaced.store(true, Ordering::SeqCst);
                }
                root.exit();
                taskkill_says
            })
        })
    };
    let signal: SendSignal = {
        let events = Arc::clone(&events);
        Arc::new(move |pid, name| push(&events, format!("{pid} {name}")))
    };
    let tree = ProcessTree::new(
        root,
        "mark",
        ProcessTreeOptions {
            platform: Some(Platform::Win32),
            read_table: Some(read_table),
            taskkill: Some(taskkill),
            signal: Some(signal),
            contain: ContainWith::Off,
            ..ProcessTreeOptions::default()
        },
    );
    Windows { tree, events }
}

#[tokio::test]
async fn waits_for_taskkill_before_anything_is_done_to_the_root_and_lets_go_once_the_table_says_so()
{
    let Windows { tree, events } = windows(true, false, false);

    assert_eq!(
        tree.end(Duration::from_millis(100)).await,
        Vec::<i64>::new()
    );

    let events = read(&events);
    assert_eq!(
        events.first().map(String::as_str),
        Some("taskkill 7001 started")
    );
    assert_eq!(
        events.get(1).map(String::as_str),
        Some("taskkill 7001 finished")
    );
    assert!(events.iter().all(|event| !event.starts_with("root ")));
    assert!(events.iter().all(|event| !event.starts_with("7002 ")));
    assert!(!is_live(&tree));
}

#[tokio::test]
async fn never_signals_a_stranger_who_took_a_descendants_pid_while_taskkill_ran() {
    let Windows { tree, events } = windows(true, false, true);
    assert_eq!(
        tree.end(Duration::from_millis(100)).await,
        Vec::<i64>::new()
    );
    assert!(
        read(&events)
            .iter()
            .all(|event| !event.starts_with("7002 "))
    );
    assert!(!is_live(&tree));

    let Windows { tree, events } = windows(true, false, true);
    tree.kill().await;
    let events = read(&events);
    assert_eq!(
        events.get(..2),
        Some(
            &[
                "taskkill 7001 started".to_string(),
                "taskkill 7001 finished".to_string()
            ][..]
        )
    );
    assert!(events.iter().all(|event| !event.starts_with("7002 ")));
    assert!(!is_live(&tree));
}

#[tokio::test]
async fn does_not_take_taskkills_word_for_it() {
    let Windows { tree, events } = windows(false, true, false);

    assert_eq!(tree.end(Duration::from_millis(100)).await, vec![CHILD]);

    let events = read(&events);
    let finished = events
        .iter()
        .position(|event| event == "taskkill 7001 finished");
    let killed = events.iter().position(|event| event == "7002 SIGKILL");
    assert!(finished.is_some() && killed > finished);
    // Not let go of: the quit path still owes it an ending.
    assert!(is_live(&tree));
    tree.dispose();
}

#[test]
fn signals_at_exit_only_remembered_descendants_whose_pid_still_names_them() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let root = FakeRoot::new(ROOT, Arc::clone(&events));
    root.exit();
    let signalled = Arc::new(Mutex::new(Vec::new()));
    let taskkilled = Arc::new(Mutex::new(Vec::new()));
    let tree = ProcessTree::new(
        root,
        "mark",
        ProcessTreeOptions {
            platform: Some(Platform::Win32),
            contain: ContainWith::Off,
            born_after: Some(10),
            read_table_sync: Some(Arc::new(|_| {
                Some(table(vec![row(CHILD, 999, "30"), row(7_004, CHILD, "25")]))
            })),
            taskkill_sync: Some({
                let taskkilled = Arc::clone(&taskkilled);
                Arc::new(move |pid| push_pid(&taskkilled, pid))
            }),
            signal: Some({
                let signalled = Arc::clone(&signalled);
                Arc::new(move |pid, _| push_pid(&signalled, pid))
            }),
            ..ProcessTreeOptions::default()
        },
    );
    tree.remember_for_test(CHILD, "20");
    tree.remember_for_test(7_004, "25");

    tree.kill_sync();

    assert_eq!(pids(&signalled), vec![7_004]);
    // The root had already gone: nothing for taskkill to walk.
    assert_eq!(pids(&taskkilled), Vec::<i64>::new());
    assert!(!is_live(&tree));
}

fn push_pid(list: &Arc<Mutex<Vec<i64>>>, pid: i64) {
    list.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(pid);
}

fn pids(list: &Arc<Mutex<Vec<i64>>>) -> Vec<i64> {
    list.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

#[tokio::test]
async fn keeps_a_roots_children_once_it_has_gone_and_leaves_a_stranger_who_inherited_a_pid_alone() {
    let born = file_time(now_ms() - 1_000);
    let later = |ms: i128| (born + ms * 10_000).to_string();
    let alive = Arc::new(Mutex::new(HashSet::from([CHILD, 7_003, 7_004])));
    let signalled = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let root = FakeRoot::new(ROOT, events);
    let rows = [
        // The root's child, created after it.
        row(CHILD, ROOT, &later(500)),
        // A stranger: it names the root's pid, but was created before the root.
        row(7_003, ROOT, &(born - 10_000_000).to_string()),
        // The child's own child, created after it.
        row(7_004, CHILD, &later(900)),
    ];
    let tree = ProcessTree::new(
        Arc::clone(&root) as Arc<dyn EndableProcess>,
        "mark",
        ProcessTreeOptions {
            platform: Some(Platform::Win32),
            contain: ContainWith::Off,
            born_after: Some(born),
            read_table: Some({
                let alive = Arc::clone(&alive);
                Arc::new(move |_| -> BoxFuture<Option<ProcessTable>> {
                    let alive = alive.lock().unwrap_or_else(PoisonError::into_inner).clone();
                    let table = table(
                        rows.iter()
                            .filter(|row| alive.contains(&row.pid))
                            .cloned()
                            .collect(),
                    );
                    Box::pin(async move { Some(table) })
                })
            }),
            taskkill: Some(Arc::new(|_| -> BoxFuture<bool> {
                Box::pin(async { true })
            })),
            signal: Some({
                let signalled = Arc::clone(&signalled);
                let alive = Arc::clone(&alive);
                Arc::new(move |pid, _| {
                    push_pid(&signalled, pid);
                    alive
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&pid);
                })
            }),
            ..ProcessTreeOptions::default()
        },
    );
    // The root goes on its own, before anything looked.
    root.exit();

    assert_eq!(
        tree.end(Duration::from_millis(100)).await,
        Vec::<i64>::new()
    );

    let signalled: HashSet<i64> = pids(&signalled).into_iter().collect();
    assert_eq!(signalled, HashSet::from([CHILD, 7_004]));
    assert!(
        alive
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&7_003)
    );
}

#[tokio::test]
async fn ends_what_a_look_found_even_when_the_look_takes_longer_than_the_grace() {
    for root_goes_first in [true, false] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let root = FakeRoot::new(ROOT, events);
        let child_alive = Arc::new(AtomicBool::new(true));
        let signalled = Arc::new(Mutex::new(Vec::new()));
        let born = file_time(now_ms() - 500);
        let tree = ProcessTree::new(
            Arc::clone(&root) as Arc<dyn EndableProcess>,
            "mark",
            ProcessTreeOptions {
                platform: Some(Platform::Win32),
                contain: ContainWith::Off,
                born_after: Some(born),
                read_table: Some({
                    let child_alive = Arc::clone(&child_alive);
                    Arc::new(move |_| -> BoxFuture<Option<ProcessTable>> {
                        let child_alive = Arc::clone(&child_alive);
                        Box::pin(async move {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            let rows = if child_alive.load(Ordering::SeqCst) {
                                vec![row(CHILD, ROOT, &(born + 10_000).to_string())]
                            } else {
                                Vec::new()
                            };
                            Some(table(rows))
                        })
                    })
                }),
                taskkill: Some({
                    let root = Arc::clone(&root);
                    Arc::new(move |_| -> BoxFuture<bool> {
                        root.exit();
                        Box::pin(async { false })
                    })
                }),
                signal: Some({
                    let signalled = Arc::clone(&signalled);
                    let child_alive = Arc::clone(&child_alive);
                    Arc::new(move |pid, _| {
                        push_pid(&signalled, pid);
                        if pid == CHILD {
                            child_alive.store(false, Ordering::SeqCst);
                        }
                    })
                }),
                ..ProcessTreeOptions::default()
            },
        );
        if root_goes_first {
            root.exit();
        }

        assert_eq!(
            tree.end(Duration::from_millis(100)).await,
            Vec::<i64>::new()
        );
        assert!(
            pids(&signalled).contains(&CHILD),
            "root goes first: {root_goes_first}"
        );
        assert!(!child_alive.load(Ordering::SeqCst));
    }
}

#[tokio::test]
async fn does_not_read_the_table_again_to_refresh_a_tree_whose_root_has_gone() {
    let reads = Arc::new(AtomicU64::new(0));
    let events = Arc::new(Mutex::new(Vec::new()));
    let root = FakeRoot::new(ROOT, events);
    root.exit();
    let tree = ProcessTree::new(
        root,
        "mark",
        ProcessTreeOptions {
            platform: Some(Platform::Win32),
            contain: ContainWith::Off,
            read_table: Some({
                let reads = Arc::clone(&reads);
                Arc::new(move |_| -> BoxFuture<Option<ProcessTable>> {
                    reads.fetch_add(1, Ordering::SeqCst);
                    Box::pin(async { Some(ProcessTable::default()) })
                })
            }),
            ..ProcessTreeOptions::default()
        },
    );
    // The exit watcher's own sweep may have read it once; a refresh adds nothing.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let before = reads.load(Ordering::SeqCst);
    tree.refresh().await;
    assert_eq!(reads.load(Ordering::SeqCst), before);
    tree.dispose();
}

#[tokio::test]
async fn reports_the_root_as_a_survivor_when_no_signal_reaches_it() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let root = FakeRoot::new(ROOT, Arc::clone(&events));
    let tree = ProcessTree::new(
        root,
        "mark",
        ProcessTreeOptions {
            platform: Some(Platform::Linux),
            contain: ContainWith::Off,
            read_table: Some(Arc::new(|_| -> BoxFuture<Option<ProcessTable>> {
                Box::pin(async { Some(ProcessTable::default()) })
            })),
            signal: Some(Arc::new(|_, _| {})),
            ..ProcessTreeOptions::default()
        },
    );

    assert_eq!(tree.end(Duration::from_millis(50)).await, vec![ROOT]);
    assert_eq!(read(&events), vec!["root SIGTERM", "root SIGKILL"]);
    assert!(is_live(&tree));
    tree.dispose();
    assert!(!is_live(&tree));
}

#[test]
fn reads_creation_times_as_bigint_reads_them() {
    assert_eq!(ticks("133000000000000000"), 133_000_000_000_000_000);
    assert_eq!(ticks(""), 0);
    assert_eq!(ticks(" 12 "), 12);
    assert_eq!(ticks("0x10"), 16);
    assert_eq!(ticks("Mon Jan  1"), 0);
    assert_eq!(file_time(0), 116_444_736_000_000_000);
}
