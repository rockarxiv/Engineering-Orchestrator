//! The scheduler's and the watch intake's decisions, against databases built from the backend's
//! own migrations and seeded as the TypeScript suites seed them (`jobs/scheduler.test.ts`,
//! `jobs/catchUp.test.ts`, `jobs/watch.test.ts`, `jobs/webhook.test.ts`): what is due when, what
//! is fired or skipped and said, what a check's answer does, and what each write owes the link.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use serde_json::{Value, json};

use super::module_host::{CheckFuture, CheckRun, Finding, ModuleOutcome, WatchCheck};
use super::*;
use crate::core::actor::Core;
use crate::core::bus::Relay;
use crate::core::clock::ManualClock;
use crate::core::ids::Sequential;
use crate::core::owns::RustOwns;
use crate::ported::write::{Asked, Pusher};

/// 2026-11-02 08:00 UTC, 09:00 in Berlin: a Monday, nowhere near a daylight-saving change.
const NINE_BERLIN: i64 = 1_793_606_400_000;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
const PROJECT: &str = "01900000-0000-7000-8000-0000000000a1";
const JOB: &str = "01900000-0000-7000-8000-0000000000b1";
const MODULE: &str = "01900000-0000-7000-8000-0000000000e1";

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The backend, as far as the subsystem reaches it: pushes and effects recorded, and
/// `isProjectReplica` answered.
#[derive(Default)]
struct Backend {
    pushes: Mutex<Vec<(String, Value)>>,
    effects: Mutex<Vec<Value>>,
    replica: Mutex<bool>,
}

impl Pusher for Backend {
    fn push(&self, channel: &str, payload: Value) {
        lock(&self.pushes).push((channel.to_owned(), payload));
    }
    fn effect(&self, effect: Value) {
        lock(&self.effects).push(effect);
    }
    fn ask(&self, question: &str, _args: Value) -> Asked {
        let answer = if question == "isProjectReplica" {
            Ok(json!(*lock(&self.replica)))
        } else {
            Err(format!("no answer to {question}"))
        };
        Box::pin(std::future::ready(answer))
    }
    fn forward(&self, _request: crate::router::Request) -> crate::router::Answer {
        Box::pin(std::future::ready(Value::Null))
    }
}

struct Relayed(Arc<Backend>);

impl Relay for Relayed {
    fn effect(&self, effect: Value) {
        lock(&self.0.effects).push(effect);
    }
}

/// What a test's check answers: each in turn, then failures.
struct Scripted {
    answers: Mutex<Vec<Result<CheckRun, String>>>,
    asked: Mutex<usize>,
}

impl Scripted {
    fn new(answers: Vec<Result<CheckRun, String>>) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(answers.into_iter().rev().collect()),
            asked: Mutex::new(0),
        })
    }
}

impl WatchCheck for Scripted {
    fn check(
        &self,
        _env: &module_host::CheckEnv,
        _job: &rows::Job,
        _module: &rows::Module,
        _trigger: &Value,
    ) -> CheckFuture {
        *lock(&self.asked) += 1;
        let answer = lock(&self.answers)
            .pop()
            .unwrap_or_else(|| Err("no more answers".into()));
        Box::pin(std::future::ready(answer))
    }
}

/// A database with EO's schema, in a file, since the store and the writer are two connections.
fn migrated_file() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "eo-jobs-{}-{}.db",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    let folder = format!(
        "{}/../../apps/desktop/src/main/db/migrations",
        env!("CARGO_MANIFEST_DIR")
    );
    let journal: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{folder}/meta/_journal.json")).unwrap_or_default(),
    )
    .unwrap_or_default();
    let connection = Connection::open(&path).expect("a database");
    connection
        .execute_batch("PRAGMA foreign_keys = OFF; PRAGMA journal_mode = WAL;")
        .expect("pragmas");
    crate::ported::store::register_functions(&connection).expect("functions");
    for entry in journal["entries"].as_array().into_iter().flatten() {
        let tag = entry["tag"].as_str().unwrap_or_default();
        let sql = std::fs::read_to_string(format!("{folder}/{tag}.sql")).expect("a migration");
        for statement in sql.split("--> statement-breakpoint") {
            if !statement.trim().is_empty() {
                connection
                    .execute_batch(statement)
                    .unwrap_or_else(|error| panic!("{tag}: {error}"));
            }
        }
    }
    connection
        .execute_batch(&format!(
            "INSERT INTO projects (id, name, key_prefix, created_at, updated_at) VALUES ('{PROJECT}', 'Scenarios', 'SC', 0, 0);
             UPDATE pipelines SET project_id = '{PROJECT}' WHERE id = 'default';
             INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at)
               SELECT '01900000-0000-7000-8000-0000000000f1', '{PROJECT}', pack_slug, slug, label, plural, container, spec_shape, action_overrides, 0
               FROM item_types WHERE slug = 'story' AND project_id IS NULL;"
        ))
        .expect("the project");
    path
}

struct Harness {
    core: Rc<Core>,
    jobs: Rc<Jobs>,
    clock: Arc<ManualClock>,
    backend: Arc<Backend>,
    path: PathBuf,
}

impl Harness {
    fn new(now: i64, check: Arc<dyn WatchCheck + Send + Sync>) -> Self {
        let path = migrated_file();
        let clock = Arc::new(ManualClock::new(now));
        let ids: Arc<dyn crate::core::ids::Ids> =
            Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>));
        let backend = Arc::new(Backend::default());
        let core = Core::new(crate::core::actor::Config {
            owns: RustOwns::of(["jobs"]),
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            ids: Arc::clone(&ids),
            relay: Arc::new(Relayed(Arc::clone(&backend))),
            subsystems: Vec::new(),
        });
        let writer = crate::ported::write::Writer::new(
            path.clone(),
            Arc::clone(&clock) as Arc<dyn Clock>,
            Arc::clone(&backend) as Arc<dyn Pusher>,
        )
        .with_ids(Arc::clone(&ids));
        let jobs = Jobs::new(
            Config {
                store: Arc::new(crate::ported::store::Store::new(path.clone())),
                writer: Arc::new(writer),
                clock: Arc::clone(&clock) as Arc<dyn Clock>,
                ids,
                check,
                attachments: Some(path.with_extension("attachments")),
                interval: MINUTE,
            },
            &core,
        );
        Self {
            core,
            jobs,
            clock,
            backend,
            path,
        }
    }

    fn db(&self) -> Connection {
        Connection::open(&self.path).expect("the database")
    }

    fn exec(&self, sql: &str) {
        self.db().execute_batch(sql).expect("the seed");
    }

    fn rows(&self, query: &str) -> Vec<Vec<Value>> {
        let db = self.db();
        let mut statement = db.prepare(query).expect("a query");
        let width = statement.column_count();
        statement
            .query_map([], |row| {
                (0..width)
                    .map(|index| {
                        row.get::<_, rusqlite::types::Value>(index)
                            .map(|value| super::versions::raw(&value))
                    })
                    .collect()
            })
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("rows")
    }

    fn pushes(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.backend.pushes))
            .into_iter()
            .map(|(channel, _)| channel)
            .collect()
    }

    fn effects(&self) -> Vec<Value> {
        std::mem::take(&mut *lock(&self.backend.effects))
    }

    /// A schedule job: every day at 09:00 in Berlin, made a minute before `created`.
    fn schedule_job(&self, created: i64, title: &str, grace: i64) {
        self.job(
            created,
            &json!({ "kind": "schedule", "schedule": { "kind": "daily", "hour": 9, "minute": 0 }, "timeZone": "Europe/Berlin", "catchUpWithinMinutes": grace }),
            title,
        );
    }

    fn job(&self, created: i64, trigger: &Value, title: &str) {
        let name = if trigger["kind"] == "watch" {
            "Watched"
        } else {
            "Daily report"
        };
        let db = self.db();
        db.execute(
            "INSERT INTO jobs (id, project_id, name, trigger, pipeline_id, template, owner_id, created_at, updated_at) \
             VALUES (?1, ?2, ?7, ?3, 'default', ?4, ?5, ?6, ?6)",
            rusqlite::params![
                JOB,
                PROJECT,
                trigger.to_string(),
                json!({ "type": "story", "title": title, "body": "Filed by {{job}}." }).to_string(),
                rows::LOCAL_PERSON_ID,
                created,
                name
            ],
        )
        .expect("the job");
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
        }
        let _ = std::fs::remove_dir_all(self.path.with_extension("attachments"));
    }
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

fn no_host() -> Arc<dyn WatchCheck + Send + Sync> {
    Arc::new(module_host::NoModuleHost)
}

// ── The schedule ────────────────────────────────────────────────────

#[test]
fn what_is_due_is_every_occurrence_since_the_last_one_in_its_own_zone() {
    let fields = desktop_schedule_rs::port::compile_schedule(
        json!({ "kind": "cron", "expression": "0 9 * * 1-5" }),
    )
    .expect("compiles")
    .0["fields"]
        .clone();
    #[allow(clippy::cast_precision_loss)]
    let at = |ms: i64| ms as f64;
    // Friday 09:00 Berlin to Monday 09:30: Friday is not after itself, the weekend is not due.
    let friday = NINE_BERLIN - 3 * DAY_MS;
    let due = schedule::due_since(
        &fields,
        "Europe/Berlin",
        at(friday),
        at(NINE_BERLIN + 30 * MINUTE_MS),
    )
    .expect("due");
    assert_eq!(due, vec![at(NINE_BERLIN)]);
    // A minute before, nothing.
    assert!(
        schedule::due_since(&fields, "Europe/Berlin", at(friday), at(NINE_BERLIN - 1))
            .expect("due")
            .is_empty()
    );
    // The same expression in New York is due five hours later in UTC.
    let due = schedule::due_since(
        &fields,
        "America/New_York",
        at(friday + 6 * HOUR_MS),
        at(NINE_BERLIN + 6 * HOUR_MS),
    )
    .expect("due");
    assert_eq!(due, vec![at(NINE_BERLIN + 6 * HOUR_MS)]);
}

#[test]
fn a_schedule_fires_on_time_and_files_the_template_on_the_entry_step() {
    let harness = Harness::new(NINE_BERLIN + 30_000, no_host());
    harness.schedule_job(NINE_BERLIN - HOUR_MS, "{{job}} for the team", 180);
    let caught = block_on(harness.jobs.run_job_tick());
    assert_eq!(
        caught,
        schedule::CaughtUp {
            fired: 1,
            skipped: 0
        }
    );
    let items = harness.rows("SELECT key, title, body, step_id, pipeline_version_id IS NOT NULL, created_by, created_at FROM items");
    assert_eq!(
        items,
        vec![vec![
            json!("SC-1"),
            json!("Daily report for the team"),
            json!("Filed by Daily report."),
            json!("worktree"),
            json!(1),
            json!(rows::LOCAL_PERSON_ID),
            json!(NINE_BERLIN + 30_000),
        ]]
    );
    assert_eq!(
        harness.rows(
            "SELECT due_at, fired_at, status, reason, item_id IS NOT NULL FROM job_occurrences"
        ),
        vec![vec![
            json!(NINE_BERLIN),
            json!(NINE_BERLIN + 30_000),
            json!("fired"),
            Value::Null,
            json!(1)
        ]]
    );
    // The never-versioned pipeline filed its v1 for the item to bind to.
    assert_eq!(
        harness.rows("SELECT number FROM pipeline_versions WHERE pipeline_id = 'default'"),
        vec![vec![json!(1)]]
    );
    // Nothing pushed: the backend's scheduler pushes nothing for what it files either.
    assert!(harness.pushes().is_empty());

    // A minute later nothing more is due.
    harness.clock.advance(MINUTE_MS);
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp::default()
    );
}

#[test]
fn a_missed_occurrence_beyond_its_grace_is_skipped_out_loud_with_an_offer() {
    // The machine slept from 08:30 Berlin to 13:00: the wall clock says so, whatever a timer counted.
    let harness = Harness::new(NINE_BERLIN + 4 * HOUR_MS, no_host());
    harness.schedule_job(NINE_BERLIN - 30 * MINUTE_MS, "Report", 60);
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp {
            fired: 0,
            skipped: 1
        }
    );
    assert!(harness.rows("SELECT id FROM items").is_empty());
    let messages = harness
        .rows("SELECT id, recipient_id, project_id, job_id, source, body, options FROM messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0][1..],
        [
            json!(rows::LOCAL_PERSON_ID),
            json!(PROJECT),
            json!(JOB),
            json!("job_skipped"),
            json!(
                "\"Daily report\" was skipped: EO was not open within an hour of 09:00. Run it now?"
            ),
            json!("[\"Run it now\",\"Leave it\"]"),
        ]
    );
    assert_eq!(
        harness.rows("SELECT status, reason, fired_at, offer_comment_id FROM job_occurrences"),
        vec![vec![
            json!("skipped"),
            json!("offline beyond grace"),
            Value::Null,
            messages[0][0].clone()
        ]]
    );
    assert_eq!(harness.pushes(), ["messages:changed"]);

    // Two days later, the next morning's is named by its date and today's by its time alone.
    harness.clock.advance(2 * DAY_MS);
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp {
            fired: 0,
            skipped: 2
        }
    );
    let bodies: Vec<Value> = harness
        .rows("SELECT body FROM messages ORDER BY created_at, id")
        .into_iter()
        .map(|row| row[0].clone())
        .collect();
    assert_eq!(
        bodies[1..],
        [
            json!(
                "\"Daily report\" was skipped: EO was not open within an hour of 09:00 on 2026-11-03. Run it now?"
            ),
            json!(
                "\"Daily report\" was skipped: EO was not open within an hour of 09:00. Run it now?"
            ),
        ]
    );
}

#[test]
fn a_paused_job_records_each_occurrence_and_says_so_once() {
    let harness = Harness::new(NINE_BERLIN + MINUTE_MS, no_host());
    harness.schedule_job(NINE_BERLIN - HOUR_MS, "Report", 180);
    harness.exec(&format!(
        "UPDATE jobs SET paused_at = {}, paused_reason = 'by hand' WHERE id = '{JOB}'",
        NINE_BERLIN - 1
    ));
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp {
            fired: 0,
            skipped: 1
        }
    );
    harness.clock.advance(DAY_MS);
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp {
            fired: 0,
            skipped: 1
        }
    );
    assert_eq!(
        harness.rows("SELECT status, reason FROM job_occurrences ORDER BY due_at"),
        vec![
            vec![json!("skipped"), json!("paused")],
            vec![json!("skipped"), json!("paused")]
        ]
    );
    assert_eq!(
        harness.rows("SELECT body, options FROM messages"),
        vec![vec![
            json!(
                "\"Daily report\" is paused, so nothing was filed for 09:00. Occurrences are recorded while it is paused and not run; resume it and the next one runs as usual."
            ),
            Value::Null
        ]]
    );
    // Resumed: the next occurrence runs, the missed ones are not caught up.
    harness.exec(&format!(
        "UPDATE jobs SET paused_at = NULL, paused_reason = NULL WHERE id = '{JOB}'"
    ));
    harness.clock.advance(DAY_MS);
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp {
            fired: 1,
            skipped: 0
        }
    );
}

#[test]
fn an_open_item_from_last_time_skips_the_next_naming_it() {
    let harness = Harness::new(NINE_BERLIN + MINUTE_MS, no_host());
    harness.schedule_job(NINE_BERLIN - HOUR_MS, "Report", 180);
    block_on(harness.jobs.run_job_tick());
    harness.clock.advance(DAY_MS);
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp {
            fired: 0,
            skipped: 1
        }
    );
    assert_eq!(
        harness.rows("SELECT body FROM messages"),
        vec![vec![json!(
            "\"Daily report\" was skipped: SC-1, which it filed last time, is still open, so nothing new was filed for 09:00. Finish it and the next occurrence runs as usual."
        )]]
    );
    // Finished: the day after fires again.
    harness.exec("UPDATE items SET step_id = 'ready_to_merge'");
    harness.clock.advance(DAY_MS);
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp {
            fired: 1,
            skipped: 0
        }
    );
}

#[test]
fn an_unreadable_schedule_is_said_once() {
    let harness = Harness::new(NINE_BERLIN, no_host());
    harness.job(
        NINE_BERLIN - HOUR_MS,
        &json!({ "kind": "schedule", "schedule": { "kind": "cron", "expression": "every so often" }, "timeZone": "Europe/Berlin" }),
        "Report",
    );
    block_on(harness.jobs.run_job_tick());
    harness.clock.advance(MINUTE_MS);
    block_on(harness.jobs.run_job_tick());
    let failed = harness.rows("SELECT status, reason FROM job_occurrences");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0][0], json!("failed"));
    let messages = harness.rows("SELECT source, body FROM messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0][0], json!("job_failed"));
    assert!(messages[0][1].as_str().is_some_and(|body| body.starts_with(
        "\"Daily report\" has a schedule EO cannot read, so nothing is being filed for it. "
    )));
}

#[test]
fn a_firing_refused_writes_a_failed_occurrence_and_tells_the_owner() {
    let harness = Harness::new(NINE_BERLIN + MINUTE_MS, no_host());
    harness.schedule_job(NINE_BERLIN - HOUR_MS, "Report", 180);
    harness.exec(&format!(
        "UPDATE pipelines SET entry_rules = '[{{\"kind\":\"description\"}},{{\"kind\":\"field\",\"field\":\"acceptance_criteria\"}}]' WHERE id = 'default';
         UPDATE jobs SET template = '{{\"type\":\"story\",\"title\":\"Report\",\"body\":null}}' WHERE id = '{JOB}'"
    ));
    block_on(harness.jobs.run_job_tick());
    assert!(harness.rows("SELECT id FROM items").is_empty());
    assert_eq!(
        harness.rows("SELECT status, reason FROM job_occurrences"),
        vec![vec![
            json!("failed"),
            json!(
                "\"Delivery\" needs these before work can enter it: a description, an Acceptance criteria."
            )
        ]]
    );
    assert_eq!(
        harness.rows("SELECT source, body FROM messages"),
        vec![vec![
            json!("job_failed"),
            json!(
                "\"Daily report\" could not run. \"Delivery\" needs these before work can enter it: a description, an Acceptance criteria."
            )
        ]]
    );
    // The key counter did not move: a refusal leaves nothing behind.
    assert!(
        harness
            .rows("SELECT next_value FROM key_counters WHERE prefix = 'SC'")
            .is_empty()
    );
}

#[test]
fn a_project_the_record_holds_is_passed_over() {
    let harness = Harness::new(NINE_BERLIN + MINUTE_MS, no_host());
    harness.schedule_job(NINE_BERLIN - HOUR_MS, "Report", 180);
    *lock(&harness.backend.replica) = true;
    assert_eq!(
        block_on(harness.jobs.run_job_tick()),
        schedule::CaughtUp::default()
    );
    assert!(harness.rows("SELECT id FROM job_occurrences").is_empty());
}

#[test]
fn the_template_fills_its_two_blanks_and_leaves_any_other_as_typed() {
    assert_eq!(
        item::date_key_in(1_793_606_400_000.0, "Europe/Berlin"),
        "2026-11-02"
    );
    assert_eq!(
        item::date_key_in(1_793_606_400_000.0 - 9.0 * 3_600_000.0, "America/New_York"),
        "2026-11-01"
    );
    let filled = item::fill_template("{{ job }}: {{owner}} {{job}}{{nope", 0.0, "Weekly");
    assert_eq!(filled, "Weekly: {{owner}} Weekly{{nope");
}

// ── Webhooks ────────────────────────────────────────────────────────

#[test]
fn a_held_event_is_released_when_the_cap_makes_room_with_its_payload_attached() {
    let harness = Harness::new(NINE_BERLIN, no_host());
    harness.job(
        NINE_BERLIN - DAY_MS,
        &json!({ "kind": "webhook", "path": "deploys", "secret": "s".repeat(32), "mapping": { "title": "/summary", "body": null, "eventKey": null, "spec": {} } }),
        "Deploy",
    );
    harness.exec(&format!(
        "UPDATE jobs SET max_items_per_hour = 1 WHERE id = '{JOB}';
         INSERT INTO job_occurrences (id, job_id, due_at, fired_at, status) VALUES ('01900000-0000-7000-8000-000000000101', '{JOB}', {t}, {t}, 'fired');
         INSERT INTO job_events (id, job_id, received_at, event_key, payload, outcome, reason) VALUES
           ('01900000-0000-7000-8000-000000000201', '{JOB}', {t}, 'e1', '{{\"summary\":\"Deploy failed\"}}', 'held', 'This job files at most 1 items an hour, and it has filed 1 in the last hour.');",
        t = NINE_BERLIN - 30 * MINUTE_MS
    ));
    // Within the hour: still held.
    assert_eq!(
        block_on(harness.jobs.release_held_webhook_events()),
        Ok(Vec::new())
    );
    harness.clock.advance(31 * MINUTE_MS);
    let released = block_on(harness.jobs.release_held_webhook_events()).expect("released");
    assert_eq!(released.len(), 1);
    assert_eq!(
        harness.rows("SELECT title FROM items"),
        vec![vec![json!("Deploy failed")]]
    );
    assert_eq!(
        harness.rows("SELECT outcome, item_id IS NOT NULL FROM job_events ORDER BY id"),
        vec![
            vec![json!("held"), json!(0)],
            vec![json!("created"), json!(1)]
        ]
    );
    assert_eq!(
        harness.rows("SELECT due_at, status FROM job_occurrences ORDER BY id"),
        vec![
            vec![json!(NINE_BERLIN - 30 * MINUTE_MS), json!("fired")],
            vec![json!(NINE_BERLIN - 30 * MINUTE_MS), json!("fired")]
        ]
    );
    assert_eq!(
        harness.rows("SELECT author_type, kind, body FROM comments"),
        vec![vec![
            json!("engine"),
            json!("note"),
            json!(webhook::WEBHOOK_PAYLOAD_NOTE)
        ]]
    );
    let attachment = harness.rows("SELECT name, mime_type, size, storage_path FROM attachments");
    assert_eq!(
        attachment[0][..3],
        [json!("payload.json"), json!("application/json"), json!(27)]
    );
    let stored = attachment[0][3]
        .as_str()
        .map(std::fs::read_to_string)
        .and_then(Result::ok);
    assert_eq!(stored.as_deref(), Some("{\"summary\":\"Deploy failed\"}"));
    let effects = harness.effects();
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0]["kind"], "commentPosted");
    // Released once: the next sweep has nothing left.
    assert_eq!(
        block_on(harness.jobs.release_held_webhook_events()),
        Ok(Vec::new())
    );
}

#[test]
fn a_paused_webhook_job_keeps_its_events_waiting() {
    let harness = Harness::new(NINE_BERLIN, no_host());
    harness.job(
        NINE_BERLIN - DAY_MS,
        &json!({ "kind": "webhook", "path": "deploys", "secret": "s".repeat(32) }),
        "Deploy",
    );
    harness.exec(&format!(
        "UPDATE jobs SET paused_at = 1 WHERE id = '{JOB}';
         INSERT INTO job_events (id, job_id, received_at, event_key, payload, outcome) VALUES
           ('01900000-0000-7000-8000-000000000201', '{JOB}', 1, 'e1', '{{}}', 'held');"
    ));
    assert_eq!(
        block_on(harness.jobs.release_held_webhook_events()),
        Ok(Vec::new())
    );
    assert!(harness.rows("SELECT id FROM items").is_empty());
}

// ── The watch intake ────────────────────────────────────────────────

fn watch_harness(
    check: Arc<dyn WatchCheck + Send + Sync>,
    every: i64,
    wait_while_open: bool,
) -> Harness {
    let harness = Harness::new(NINE_BERLIN, check);
    harness.job(
        NINE_BERLIN - DAY_MS,
        &json!({ "kind": "watch", "moduleId": MODULE, "inputs": {}, "everyMinutes": every, "waitWhileOpen": wait_while_open }),
        "Watched",
    );
    harness.exec(&format!(
        "INSERT INTO modules (id, slug, name, description, code, manifest, approved_at, created_at, updated_at) VALUES
           ('{MODULE}', 'pull-requests', 'Pull requests', 'Finds them.', 'export default {{}}',
            '{{\"watch\":true,\"results\":[\"broken\"],\"inputs\":{{}}}}', 1, 1, 1);"
    ));
    harness
}

fn waiting(findings: &[(&str, &str)]) -> Result<CheckRun, String> {
    Ok(CheckRun {
        outcome: ModuleOutcome::Answered {
            result: "waiting".into(),
            detail: "Looked.".into(),
            findings: Some(
                findings
                    .iter()
                    .map(|(key, title)| Finding {
                        key: (*key).into(),
                        title: (*title).into(),
                        body: None,
                        spec: None,
                        existing_branch: None,
                        repository: None,
                    })
                    .collect(),
            ),
            news: None,
            reason: None,
        },
        output: "checked\n".into(),
    })
}

#[test]
fn a_watch_check_files_each_new_finding_once_and_waits_its_interval() {
    let check = Scripted::new(vec![
        waiting(&[("pr-1", "Review #1")]),
        waiting(&[("pr-1", "Review #1"), ("pr-2", "Review #2")]),
    ]);
    let harness = watch_harness(
        Arc::clone(&check) as Arc<dyn WatchCheck + Send + Sync>,
        10,
        false,
    );
    let tick = block_on(harness.jobs.run_watch_tick());
    assert_eq!(tick.checked, vec![JOB.to_owned()]);
    assert_eq!(tick.filed.len(), 1);
    assert_eq!(
        harness.rows("SELECT title FROM items"),
        vec![vec![json!("Review #1")]]
    );
    assert_eq!(harness.pushes(), ["items:changed"]);
    assert_eq!(
        harness.effects(),
        [json!({ "kind": "stateChanged", "promptly": false })]
    );
    assert_eq!(
        harness
            .rows("SELECT last_answer, next_check_at, consecutive_failures FROM job_watch_states"),
        vec![vec![
            json!("waiting"),
            json!(NINE_BERLIN + 10 * MINUTE_MS),
            json!(0)
        ]]
    );
    assert_eq!(
        harness.rows("SELECT answer, detail, finding_count, json_array_length(filed_item_ids), output FROM job_watch_checks"),
        vec![vec![json!("waiting"), json!("Looked."), json!(1), json!(1), json!("checked\n")]]
    );
    // Not due for ten minutes.
    harness.clock.advance(5 * MINUTE_MS);
    assert!(block_on(harness.jobs.run_watch_tick()).checked.is_empty());
    harness.clock.advance(5 * MINUTE_MS);
    let tick = block_on(harness.jobs.run_watch_tick());
    assert_eq!(tick.filed.len(), 1, "pr-1 is not filed twice");
    assert_eq!(
        harness.rows("SELECT title FROM items ORDER BY key"),
        vec![vec![json!("Review #1")], vec![json!("Review #2")]]
    );
    assert_eq!(*lock(&check.asked), 2);
}

#[test]
fn a_check_that_fails_backs_off_and_the_sixth_pauses_the_job() {
    let failures: Vec<Result<CheckRun, String>> = (0..6).map(|_| Err("boom".into())).collect();
    let harness = watch_harness(Scripted::new(failures), 10, false);
    let delays = [1, 2, 5, 10, 30];
    for (index, delay) in delays.iter().enumerate() {
        block_on(harness.jobs.run_watch_tick());
        let state = harness
            .rows("SELECT consecutive_failures, next_check_at, last_error FROM job_watch_states");
        let now = harness.clock.now_ms();
        assert_eq!(
            state,
            vec![vec![
                json!(index + 1),
                json!(now + delay * MINUTE_MS),
                json!("The check crashed: boom")
            ]]
        );
        harness.clock.advance(delay * MINUTE_MS);
    }
    block_on(harness.jobs.run_watch_tick());
    assert_eq!(
        harness.rows("SELECT paused_reason FROM jobs"),
        vec![vec![json!("watch")]]
    );
    assert_eq!(
        harness.rows("SELECT body FROM messages"),
        vec![vec![json!(
            "\"Watched\" is paused: its check failed 6 times in a row, and after 6 EO stops retrying. The last error was: The check crashed: boom Resume the job once it should try again."
        )]]
    );
    // Paused: not checked again.
    harness.clock.advance(DAY_MS);
    assert!(block_on(harness.jobs.run_watch_tick()).checked.is_empty());
}

#[test]
fn a_declared_result_pauses_at_once_and_an_undeclared_one_is_a_failure() {
    let declared = Ok(CheckRun {
        outcome: ModuleOutcome::Answered {
            result: "broken".into(),
            detail: " Token expired. ".into(),
            findings: None,
            news: None,
            reason: None,
        },
        output: String::new(),
    });
    let harness = watch_harness(Scripted::new(vec![declared]), 10, false);
    block_on(harness.jobs.run_watch_tick());
    assert_eq!(
        harness.rows("SELECT paused_reason FROM jobs"),
        vec![vec![json!("watch")]]
    );
    assert_eq!(
        harness.rows("SELECT body FROM messages"),
        vec![vec![json!(
            "\"Watched\" is paused: its module \"Pull requests\" answered \"broken\": Token expired. Resume the job once that is dealt with, and it checks again at once."
        )]]
    );
    assert_eq!(
        harness.rows("SELECT next_check_at, last_answer FROM job_watch_states"),
        vec![vec![Value::Null, json!("broken")]]
    );

    let undeclared = Ok(CheckRun {
        outcome: ModuleOutcome::Answered {
            result: "odd".into(),
            detail: String::new(),
            findings: None,
            news: None,
            reason: None,
        },
        output: String::new(),
    });
    let harness = watch_harness(Scripted::new(vec![undeclared]), 10, false);
    block_on(harness.jobs.run_watch_tick());
    assert_eq!(
        harness.rows("SELECT answer, detail FROM job_watch_checks"),
        vec![vec![
            json!("failed"),
            json!(
                "\"Pull requests\" answered \"odd\", which is neither waiting nor one of the results it declares."
            )
        ]]
    );
    assert_eq!(
        harness.rows("SELECT consecutive_failures FROM job_watch_states"),
        vec![vec![json!(1)]]
    );
}

#[test]
fn with_no_module_host_a_check_fails_in_the_backends_words() {
    let harness = watch_harness(no_host(), 10, false);
    block_on(harness.jobs.run_watch_tick());
    assert_eq!(
        harness.rows("SELECT last_error FROM job_watch_states"),
        vec![vec![json!(
            "\"Pull requests\" cannot run: EO here has no module host to run it on."
        )]]
    );
}

#[test]
fn wait_while_open_holds_the_job_on_the_item_it_filed() {
    let harness = watch_harness(
        Scripted::new(vec![waiting(&[("pr-1", "Review #1")])]),
        1,
        true,
    );
    block_on(harness.jobs.run_watch_tick());
    harness.clock.advance(MINUTE_MS);
    let tick = block_on(harness.jobs.run_watch_tick());
    assert_eq!(tick.held, vec![JOB.to_owned()]);
    let item = harness.rows("SELECT id FROM items");
    assert_eq!(
        harness.rows("SELECT waiting_for_item_id FROM job_watch_states"),
        vec![item[0].clone()]
    );
}

#[test]
fn a_finding_refused_is_told_once_per_reason() {
    let check = Scripted::new(vec![
        waiting(&[("pr-1", "Review #1")]),
        waiting(&[("pr-1", "Review #1")]),
    ]);
    let harness = watch_harness(check, 1, false);
    harness.exec(&format!(
        "UPDATE pipelines SET entry_rules = '[{{\"kind\":\"description\"}}]' WHERE id = 'default';
         UPDATE jobs SET template = '{{\"type\":\"story\",\"title\":\"Found\",\"body\":null}}' WHERE id = '{JOB}'"
    ));
    block_on(harness.jobs.run_watch_tick());
    harness.clock.advance(MINUTE_MS);
    block_on(harness.jobs.run_watch_tick());
    assert_eq!(
        harness.rows("SELECT outcome, reason FROM job_events"),
        vec![vec![
            json!("refused"),
            json!("\"Delivery\" needs these before work can enter it: a description.")
        ]]
    );
    assert_eq!(
        harness.rows("SELECT body FROM messages"),
        vec![vec![json!(
            "\"Watched\" could not file \"Review #1\" (pr-1), which its module found. \"Delivery\" needs these before work can enter it: a description."
        )]]
    );
    // The repeat's failed occurrence was taken back with it.
    assert_eq!(
        harness.rows("SELECT count(*) FROM job_occurrences"),
        vec![vec![json!(1)]]
    );
}

// ── The loops ───────────────────────────────────────────────────────

#[test]
fn both_loops_tick_at_launch_and_every_minute_and_a_kick_is_remembered() {
    let check = Scripted::new((0..10).map(|_| waiting(&[])).collect());
    let harness = watch_harness(
        Arc::clone(&check) as Arc<dyn WatchCheck + Send + Sync>,
        1,
        false,
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .expect("a runtime");
    let local = tokio::task::LocalSet::new();
    let checked = RefCell::new(Vec::new());
    local.block_on(&runtime, async {
        let settle = || async {
            for _ in 0..50 {
                tokio::task::yield_now().await;
            }
        };
        harness.jobs.start();
        settle().await;
        checked.borrow_mut().push(*lock(&check.asked));
        // A kick before the interval sweeps at once, but the job is not due again yet.
        harness.jobs.kick_watch();
        settle().await;
        checked.borrow_mut().push(*lock(&check.asked));
        harness.clock.advance(MINUTE_MS);
        tokio::time::advance(MINUTE).await;
        settle().await;
        checked.borrow_mut().push(*lock(&check.asked));
        // Through the subsystem's door, as the backend's `call core.jobs.kickWatch` arrives.
        let answer = harness.jobs.call(&harness.core, "kickWatch", json!({}));
        assert!(answer.is_some_and(|_| true));
        assert!(
            harness
                .jobs
                .call(&harness.core, "nope", json!({}))
                .is_none()
        );
        harness.jobs.stop();
    });
    assert_eq!(*checked.borrow(), vec![1, 1, 2]);
}

// ── Module entry rules at a job's door ──────────────────────────────

/// The real module host, run by `node`, or `None` where this machine has no Node.
fn real_host(harness_path: &std::path::Path) -> Option<Arc<dyn WatchCheck + Send + Sync>> {
    let host_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/src/main/modules/moduleHost.mjs");
    let node = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    (node && host_path.exists()).then(|| {
        Arc::new(module_host::ModuleHost::new(
            module_host::ModuleHostCommand {
                node: "node".into(),
                host_path,
            },
            harness_path
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default(),
            module_host::KeychainSource::Known(crate::link::Keychain {
                scheme: "linux",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            }),
        )) as Arc<dyn WatchCheck + Send + Sync>
    })
}

/// A schedule job onto `default`, whose entry rule runs an entry check answering with `answer`.
fn gated(check: Option<Arc<dyn WatchCheck + Send + Sync>>, answer: &str) -> Option<Harness> {
    let probe = migrated_file();
    let check = match check {
        Some(check) => check,
        None => real_host(&probe)?,
    };
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", probe.display()));
    }
    let harness = Harness::new(NINE_BERLIN + MINUTE_MS, check);
    harness.schedule_job(NINE_BERLIN - DAY_MS, "Report", 60);
    let code = format!("export default async function run(ctx) {{ return {answer}; }}");
    let manifest = json!({
        "name": "Gate", "description": "", "inputs": {},
        "needs": { "bin": [], "env": [], "network": false, "item": false, "comment": false, "attach": false, "create": false },
        "results": [], "entryCheck": true,
    });
    let db = harness.db();
    db.execute(
        "INSERT INTO modules (id, slug, name, description, code, manifest, approved_at, created_at, updated_at) \
         VALUES (?1, 'gate', 'Gate', 'Gates.', ?2, ?3, 1, 1, 1)",
        rusqlite::params![MODULE, code, manifest.to_string()],
    )
    .expect("the module");
    db.execute(
        "UPDATE pipelines SET entry_rules = ?1 WHERE id = 'default'",
        rusqlite::params![json!([{ "kind": "module", "module": MODULE }]).to_string()],
    )
    .expect("the rule");
    Some(harness)
}

#[test]
fn a_module_entry_rule_is_run_before_the_firing_and_its_refusal_is_the_occurrence_s() {
    let Some(harness) = gated(
        None,
        "{ ok: true, result: \"refuse\", detail: \"\", reason: \"Not on a Monday.  \" }",
    ) else {
        return;
    };
    block_on(harness.jobs.run_job_tick());
    assert!(harness.rows("SELECT id FROM items").is_empty());
    assert_eq!(
        harness.rows("SELECT status, reason FROM job_occurrences"),
        vec![vec![
            json!("failed"),
            json!(
                "\"Delivery\" needs these before work can enter it: a pass from \"Gate\", which refused it: Not on a Monday."
            )
        ]]
    );
}

#[test]
fn a_module_entry_rule_that_passes_lets_the_item_in() {
    let Some(harness) = gated(None, "{ ok: true, result: \"pass\", detail: \"\" }") else {
        return;
    };
    block_on(harness.jobs.run_job_tick());
    assert_eq!(
        harness.rows("SELECT status FROM job_occurrences"),
        vec![vec![json!("fired")]]
    );
    assert_eq!(
        harness.rows("SELECT title FROM items"),
        vec![vec![json!("Report")]]
    );
}

#[test]
fn with_no_module_host_a_module_entry_rule_refuses_saying_so() {
    let Some(harness) = gated(
        Some(no_host()),
        "{ ok: true, result: \"pass\", detail: \"\" }",
    ) else {
        return;
    };
    block_on(harness.jobs.run_job_tick());
    assert_eq!(
        harness.rows("SELECT reason FROM job_occurrences"),
        vec![vec![json!(
            "\"Delivery\" needs these before work can enter it: a pass from \"Gate\", which cannot run here: EO here has no module host to run it on."
        )]]
    );
}

#[test]
fn a_finding_naming_an_existing_branch_is_judged_as_create_item_judges_it() {
    let check = Scripted::new(vec![Ok(CheckRun {
        outcome: ModuleOutcome::answered(
            "waiting",
            "",
            Some(vec![
                Finding {
                    key: "a".into(),
                    title: "Bad".into(),
                    body: None,
                    spec: None,
                    existing_branch: Some("a..b".into()),
                    repository: None,
                },
                Finding {
                    key: "b".into(),
                    title: "Nowhere".into(),
                    body: None,
                    spec: None,
                    existing_branch: Some("fix/7".into()),
                    repository: None,
                },
            ]),
        ),
        output: String::new(),
    })]);
    let harness = watch_harness(check, 10, false);
    block_on(harness.jobs.run_watch_tick());
    assert_eq!(
        harness.rows("SELECT event_key, reason FROM job_events ORDER BY event_key"),
        vec![
            vec![
                json!("a"),
                json!(
                    "\"Bad\" names an existing branch EO cannot use. \"a..b\" is not a branch name git would accept: it contains \"..\", \"@{\" or \"//\"."
                )
            ],
            vec![
                json!("b"),
                json!(
                    "\"Nowhere\" names `fix/7` as the branch to work on, but it would land on a step that does not work on a branch of a git repository, so there is nothing to check it out in. Leave the branch out, or put it on a pipeline that works on a branch."
                )
            ],
        ]
    );
}

#[test]
fn run_it_now_on_a_skip_fires_that_occurrence_once_with_its_own_due_time() {
    let harness = Harness::new(NINE_BERLIN + 4 * HOUR_MS, no_host());
    harness.schedule_job(NINE_BERLIN - 30 * MINUTE_MS, "Report", 60);
    block_on(harness.jobs.run_job_tick());
    let offered = harness.rows("SELECT id FROM messages");
    let offer = offered[0][0].as_str().expect("the offer").to_owned();
    let answered = |answer: &str, job: &str| {
        json!({
            "id": offer,
            "source": "job_skipped",
            "jobId": job,
            "handledHow": "answered",
            "answer": answer,
        })
    };
    // "Leave it" is an answer that does nothing; so is a message naming another job.
    assert_eq!(
        block_on(harness.jobs.answer_skip(&answered("Leave it", JOB))),
        Ok(Value::Null)
    );
    assert_eq!(
        block_on(harness.jobs.answer_skip(&answered("Run it now", "another"))),
        Ok(Value::Null)
    );
    assert!(harness.rows("SELECT id FROM items").is_empty());
    // "Run it now" fires the occurrence the message offered, at its own due time.
    let fired = block_on(harness.jobs.answer_skip(&answered("Run it now", JOB))).expect("fired");
    assert_eq!(fired["fired"], json!(true));
    assert_eq!(fired["problem"], Value::Null);
    let item = fired["itemId"].as_str().expect("an item").to_owned();
    assert_eq!(
        harness.rows("SELECT id FROM items"),
        vec![vec![json!(item)]]
    );
    assert_eq!(
        harness.rows("SELECT status, due_at, item_id FROM job_occurrences WHERE status = 'fired'"),
        vec![vec![json!("fired"), json!(NINE_BERLIN), json!(item)]]
    );
    assert!(harness.pushes().contains(&"items:changed".to_owned()));
    // Answered again from a second screen: an occurrence fires once.
    assert_eq!(
        block_on(harness.jobs.answer_skip(&answered("Run it now", JOB))),
        Ok(Value::Null)
    );
    assert_eq!(harness.rows("SELECT id FROM items").len(), 1);
}
