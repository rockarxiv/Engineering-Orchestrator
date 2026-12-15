//! The repo's own tests: `db.transaction`'s boundaries made real, and the lists that say what is
//! ported. What each port answers is held to the TypeScript by `apps/shell/tests/ported/repo.rs` and
//! `apps/shell/tests/ported/repo_parity.rs`.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{PORTED, StoreUnported, TABLES, Unwired, WRITES, answer, ports};
use crate::core::store::{Outcome, Recorder, Store, Thrown};
use crate::core::unported::{Unported, is_undefined};
use crate::ported::write::{Asked, Pusher, Writer};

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

const SCHEMA: &str = "CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);";

/// A database file of its own, removed when dropped.
struct File(std::path::PathBuf);

impl File {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("eo-repo-{}-{name}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        rusqlite::Connection::open(&path)
            .and_then(|connection| connection.execute_batch(SCHEMA))
            .expect("the schema");
        Self(path)
    }

    fn store(&self) -> Store {
        let connection = rusqlite::Connection::open(&self.0).expect("the database");
        let writer = Writer::from_connection(
            connection,
            Arc::new(crate::core::ManualClock::new(7)),
            Arc::new(Nowhere),
        )
        .expect("a writer");
        Store::new(Arc::new(writer), Rc::new(Recorder::default()))
    }

    /// The settings as another connection sees them: what is committed.
    fn committed(&self) -> Vec<String> {
        let connection = rusqlite::Connection::open(&self.0).expect("the database");
        let mut statement = connection
            .prepare("SELECT key FROM app_settings ORDER BY key")
            .expect("a statement");
        statement
            .query_map([], |row| row.get(0))
            .expect("the keys")
            .collect::<rusqlite::Result<_>>()
            .expect("the keys")
    }

    /// Whether another connection may take the write lock now.
    fn writable(&self) -> bool {
        let connection = rusqlite::Connection::open(&self.0).expect("the database");
        connection
            .busy_timeout(std::time::Duration::ZERO)
            .expect("no waiting");
        let taken = connection.execute_batch("BEGIN IMMEDIATE; ROLLBACK;");
        taken.is_ok()
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn ask(store: &Store, function: &str, args: Value) -> Outcome<Value> {
    let args = args.as_array().cloned().unwrap_or_default();
    answer(store, function, &args).expect("a ported name")
}

#[test]
fn a_transaction_holds_the_write_lock_from_its_start_and_commits_its_writes_together() {
    let file = File::new("commit");
    let store = file.store();
    let begun = ask(&store, "transaction", json!([])).expect("begun");
    assert!(is_undefined(&begun));
    assert!(store.in_transaction());
    // `BEGIN IMMEDIATE`: nobody else may write, though nothing has been written yet.
    assert!(!file.writable());
    ask(&store, "setSetting", json!(["a", 1])).expect("written");
    ask(&store, "setSetting", json!(["b", 2])).expect("written");
    // Inside it, the writes read back; outside it, nothing is there yet.
    assert_eq!(ask(&store, "getSetting", json!(["a", null])), Ok(json!(1)));
    assert!(file.committed().is_empty());
    ask(&store, "transaction.end", json!(["committed"])).expect("committed");
    assert!(!store.in_transaction());
    assert!(file.writable());
    assert_eq!(file.committed(), ["a", "b"]);
}

#[test]
fn a_transaction_rolled_back_leaves_nothing_of_its_writes() {
    let file = File::new("rollback");
    let store = file.store();
    ask(&store, "setSetting", json!(["kept", true])).expect("written");
    ask(&store, "transaction", json!([])).expect("begun");
    ask(&store, "setSetting", json!(["gone", 1])).expect("written");
    ask(&store, "clearSetting", json!(["kept"])).expect("cleared");
    ask(&store, "transaction.end", json!(["rolledBack"])).expect("rolled back");
    assert_eq!(file.committed(), ["kept"]);
    assert!(file.writable());
}

#[test]
fn a_transaction_inside_one_is_a_savepoint_and_a_failed_write_rolls_back_only_itself() {
    let file = File::new("nested");
    let store = file.store();
    ask(&store, "transaction", json!([])).expect("begun");
    ask(&store, "setSetting", json!(["outer", 1])).expect("written");
    ask(&store, "transaction", json!([])).expect("nested");
    ask(&store, "setSetting", json!(["inner", 1])).expect("written");
    ask(&store, "transaction.end", json!(["rolledBack"])).expect("rolled back");
    // A write that fails (the column is NOT NULL) undoes only its own savepoint.
    let refused = ask(&store, "setSetting", json!(["null", null]));
    assert_eq!(
        refused,
        Err(Thrown(
            "NOT NULL constraint failed: app_settings.value".into()
        ))
    );
    ask(&store, "setSetting", json!(["after", 2])).expect("written");
    assert!(file.committed().is_empty());
    ask(&store, "transaction.end", json!(["committed"])).expect("committed");
    assert_eq!(file.committed(), ["after", "outer"]);
}

#[test]
fn ending_a_transaction_nobody_began_throws() {
    let file = File::new("unbegun");
    let store = file.store();
    assert_eq!(
        ask(&store, "transaction.end", json!(["committed"])),
        Err(Thrown("no transaction is open".into()))
    );
}

#[test]
fn what_is_ported_and_what_stays_a_table_are_told_apart() {
    for name in PORTED {
        assert!(
            !TABLES.iter().any(|(table, _)| table == name),
            "{name} is both ported and a table"
        );
        assert!(ports(name));
    }
    for name in WRITES {
        assert!(PORTED.contains(name), "{name} writes but is not ported");
    }
    let mut seen = std::collections::BTreeSet::new();
    for name in PORTED {
        assert!(seen.insert(*name), "{name} is listed twice");
    }
    for (name, why) in TABLES {
        assert!(!why.is_empty(), "{name} says why it stays a table");
        assert!(!ports(name));
    }
}

#[test]
fn every_ported_name_is_answered_and_every_other_one_handed_on() {
    let file = File::new("names");
    let store = file.store();
    for name in PORTED {
        if name.starts_with("transaction") {
            continue;
        }
        // Most tables are not in this database: what matters is that the name is answered here.
        assert!(
            answer(&store, name, &[]).is_some(),
            "{name} is not answered"
        );
    }
    // What the core does not hold is handed on: the record's section locks.
    assert!(answer(&store, "sectionLockFor", &[]).is_none());
    // A window on a thread is the thread view's, and handed on.
    assert!(
        answer(
            &store,
            "listCommentsForItem",
            &[json!("i"), json!({ "newest": 5 })]
        )
        .is_none()
    );

    struct Rest;
    impl Unported for Rest {
        fn call(&self, function: &str, _: Vec<Value>) -> Outcome<Value> {
            Ok(json!({ "rest": function }))
        }
    }
    let unported = StoreUnported::new(&store, &Rest);
    assert_eq!(
        unported.call("stepFor", vec![]),
        Ok(json!({ "rest": "stepFor" }))
    );
    assert_eq!(
        unported.call("getSetting", vec![json!("x"), json!("fallback")]),
        Ok(json!("fallback"))
    );
}

#[test]
#[should_panic(expected = "sideCall is not ported yet")]
fn an_unwired_seam_fails_loudly_with_its_name() {
    let _ = Unwired.call("sideCall", Vec::new());
}
