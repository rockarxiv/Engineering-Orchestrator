//! The store's own tests: the invariants its sources must keep (rust/CORE.md §3.6), and how its
//! announcements reach the core's bus. What each function does is held to the TypeScript by
//! `apps/shell/tests/ported/store.rs`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::{Announce, Store, comments};
use crate::core::bus::{Announcement, Bus, Kind, Relay};
use crate::core::owns::RustOwns;
use crate::ported::write::{Asked, Pusher, Writer};

/// Every Rust source under `dir`, tests apart.
fn sources(dir: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && path.file_name().is_none_or(|name| name != "tests.rs")
        {
            into.push(path);
        }
    }
}

/// Each SQL statement in `source` that starts with `verb` (case aside): the text from it to the
/// end of its string literal.
fn statements<'a>(source: &'a str, verb: &str) -> Vec<&'a str> {
    let lower = source.to_ascii_lowercase();
    let verb = verb.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find(&verb) {
        let start = from + at;
        let end = source[start..]
            .find('"')
            .map_or(source.len(), |close| start + close);
        found.push(&source[start..end]);
        from = start + verb.len();
    }
    found
}

/// The files of `dir` with a statement starting `verb` whose text names `column`.
fn offenders(dir: &Path, verb: &str, column: &str, allowed: &[&str]) -> Vec<String> {
    let mut files = Vec::new();
    sources(dir, &mut files);
    files.sort();
    files
        .into_iter()
        .filter(|path| !allowed.iter().any(|allowed| path.ends_with(allowed)))
        .filter(|path| {
            let source = std::fs::read_to_string(path).unwrap_or_default();
            statements(&source, verb)
                .iter()
                .any(|statement| statement.to_ascii_lowercase().contains(column))
        })
        .map(|path| path.display().to_string())
        .collect()
}

#[test]
fn only_transition_item_moves_an_item() {
    // Invariant 1, as `db/architecturalInvariants.test.ts` holds it of the TypeScript: no
    // statement but `transition_item`'s writes `items.step_id`.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert_eq!(
        offenders(
            &src,
            "UPDATE items",
            "step_id",
            &["core/store/transitions.rs"]
        ),
        Vec::<String>::new()
    );
    // …and that one does: it is the store's, and it sets the step.
    let transitions =
        std::fs::read_to_string(src.join("core/store/transitions.rs")).unwrap_or_default();
    assert!(
        transitions.contains("UPDATE items SET {}")
            && transitions.contains("(\"step_id\", bind(&to_step))")
    );
}

#[test]
fn nothing_rewrites_a_run_event() {
    // Invariant 3: `run_events` is append-only. Deleting an item is the one exception (KAN-30),
    // and `channels/removals.rs`' `deleteItem` is the one Rust that deletes an item.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert_eq!(
        offenders(&src, "UPDATE run_events", "run_events", &[]),
        Vec::<String>::new()
    );
    assert_eq!(
        offenders(
            &src,
            "DELETE FROM run_events",
            "run_events",
            &["core/channels/removals.rs"]
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        offenders(&src, "REPLACE INTO run_events", "run_events", &[]),
        Vec::<String>::new()
    );
}

#[test]
fn the_scans_catch_what_they_look_for() {
    let dir = std::env::temp_dir().join(format!("eo-store-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory");
    for (name, text) in [
        (
            "moves.rs",
            "fn f(c: &C) { c.execute(\"update items set title = ?1, step_id = ?2 WHERE id = ?3\", []); }",
        ),
        (
            "archives.rs",
            "fn f(c: &C) { c.execute(\"UPDATE items SET archived_at = ?1 WHERE id = ?2\", []); }",
        ),
        (
            "rewrites.rs",
            "fn f(c: &C) { c.execute(\"DELETE FROM run_events WHERE run_id = ?1\", []); }",
        ),
    ] {
        std::fs::write(dir.join(name), text).expect("written");
    }
    let named = |found: Vec<String>| -> Vec<String> {
        found
            .iter()
            .filter_map(|path| Path::new(path).file_name()?.to_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(
        named(offenders(&dir, "UPDATE items", "step_id", &[])),
        ["moves.rs"]
    );
    assert_eq!(
        named(offenders(&dir, "DELETE FROM run_events", "run_events", &[])),
        ["rewrites.rs"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ── Announcements on the core's bus ─────────────────────────────────

#[derive(Default)]
struct Relayed(Mutex<Vec<Value>>);

impl Relay for Relayed {
    fn effect(&self, effect: Value) {
        if let Ok(mut effects) = self.0.lock() {
            effects.push(effect);
        }
    }
}

struct Nowhere;

impl Pusher for Nowhere {
    fn push(&self, channel: &str, _: Value) {
        panic!("{channel} was pushed")
    }
    fn effect(&self, effect: Value) {
        panic!("{effect} went the ported writes' way")
    }
    fn ask(&self, question: &str, _: Value) -> Asked {
        panic!("{question} was asked")
    }
    fn forward(&self, request: crate::router::Request) -> crate::router::Answer {
        panic!("{} was handed back", request.channel)
    }
}

/// A store on a bus, over a table of one comment.
fn on_a_bus(owns: RustOwns) -> (Store, Rc<Bus>, Arc<Relayed>) {
    let connection = rusqlite::Connection::open_in_memory().expect("a database");
    connection
        .execute_batch(
            "CREATE TABLE comments (id TEXT PRIMARY KEY, item_id TEXT NOT NULL, pinned INTEGER NOT NULL DEFAULT 0, pinned_at INTEGER);
             INSERT INTO comments (id, item_id) VALUES ('c1', 'i1');",
        )
        .expect("the table");
    let writer = Writer::from_connection(
        connection,
        Arc::new(crate::core::ManualClock::new(5)),
        Arc::new(Nowhere),
    )
    .expect("a writer");
    let relayed = Arc::new(Relayed::default());
    let bus = Rc::new(Bus::new(owns, Arc::clone(&relayed) as Arc<dyn Relay>));
    (
        Store::new(Arc::new(writer), Rc::clone(&bus) as Rc<dyn Announce>),
        bus,
        relayed,
    )
}

#[test]
fn a_write_is_announced_on_the_bus_and_relayed_while_node_holds_the_listeners() {
    let (store, bus, relayed) = on_a_bus(RustOwns::none());
    let heard = Rc::new(RefCell::new(Vec::new()));
    let into = Rc::clone(&heard);
    let _ = bus.subscribe(Kind::CommentPinned, move |announcement| {
        into.borrow_mut().push(announcement.clone());
        Ok(())
    });
    comments::set_comment_pinned(&store, "c1", true, &json!({})).expect("pinned");
    let pinned = Announcement::CommentPinned {
        comment_id: "c1".into(),
        item_id: "i1".into(),
        pinned: true,
    };
    assert_eq!(heard.borrow().as_slice(), std::slice::from_ref(&pinned));
    assert_eq!(*relayed.0.lock().expect("relayed"), [pinned.to_effect()]);
}

#[test]
fn under_core_a_write_is_relayed_while_node_listens_and_a_hold_drops_everything() {
    let (store, bus, relayed) = on_a_bus(RustOwns::of(["core"]));
    let heard = Rc::new(RefCell::new(0));
    let into = Rc::clone(&heard);
    let _ = bus.subscribe(Kind::CommentPinned, move |_| {
        *into.borrow_mut() += 1;
        Ok(())
    });
    comments::set_comment_pinned(&store, "c1", false, &json!({})).expect("unpinned");
    assert_eq!(*heard.borrow(), 1);
    // `withEventsHeld`, whether asked of the store or of the bus.
    store.hold(|| comments::set_comment_pinned(&store, "c1", true, &json!({})).expect("pinned"));
    bus.hold(|| comments::set_comment_pinned(&store, "c1", false, &json!({})).expect("unpinned"));
    assert_eq!(*heard.borrow(), 1);
    // The device record's queue, the trial loop and the recorder are Node's until the flip, so
    // the one write not held is relayed to them too (rust/W7D.md, "The flip", step 4).
    let unpinned = Announcement::CommentPinned {
        comment_id: "c1".into(),
        item_id: "i1".into(),
        pinned: false,
    };
    assert_eq!(*relayed.0.lock().expect("relayed"), [unpinned.to_effect()]);
    // A write the store makes still lands while held.
    let pinned: i64 = store
        .read(|connection| {
            connection.query_row("SELECT pinned FROM comments", [], |row| row.get(0))
        })
        .expect("read");
    assert_eq!(pinned, 0);
}

/// `isReplica` reads the sign-in and the item on the writer a write holds (rust/W8.md M1a): asked
/// inside one it would wait on itself, so it says so instead; asked before, it is answered.
#[test]
fn the_replica_marker_is_never_asked_inside_a_write() {
    let (store, _, _) = on_a_bus(RustOwns::default());
    let store = store.with_replicas(Rc::new(|item: Option<&str>| item == Some("i1")));
    assert!(store.is_replica(Some("i1")));
    let inside = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = store.write(|_| Ok(store.is_replica(Some("i1"))));
    }));
    let said = inside.expect_err("asked inside a write, it panics rather than hanging");
    let said = said
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| said.downcast_ref::<&str>().map(|said| (*said).to_owned()))
        .unwrap_or_default();
    assert!(
        said.contains("isReplica was asked inside a store write"),
        "{said}"
    );
    let inside_a_read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = store.read(|_| Ok(store.is_replica(None)));
    }));
    assert!(inside_a_read.is_err());
    // The count unwinds with the panic: the next question is answered.
    assert!(!store.is_replica(Some("i2")));
}
