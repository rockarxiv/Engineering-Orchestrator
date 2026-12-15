//! What a run may spend (rust/W7D.md, S9): the supervisor's `checkBudgetGuard` (EO-211), a job
//! occurrence's budget (`jobs/budget.ts`'s `occurrenceOverBudget`, `budgetRefusal` and
//! `pauseForBudget`, EO-307), the organisation's backends and a person's day
//! (`policy/policy.ts`'s `overPersonBudgetForItem`, the supervisor's `personDayOverspent`, EO-328)
//! and `policy/personBudget.ts` (`ownerOfItem`, `parkForPersonBudget`).
//!
//! The sentences an organisation's policy says are `packages/core/src/policy.ts`', written here
//! as `core-policy-rs` (the gated port, which the shell does not link) writes them. The sums are `runsRepo.ts`' and `sideCallsRepo.ts`', previews left out, side calls'
//! micro-cents rounded once to cents. The day is the machine's local calendar day
//! (`startOfDay`), in the zone V8 would read (`jobs::item::local_zone`).

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use super::run_supervisor::text;
use crate::core::store::{Outcome, Store, comments, messages};

/// `POLICY_KEY`.
use crate::core::record::local_record::POLICY_KEY;

/// `JOB_MESSAGE_SOURCE.budget`.
pub const JOB_BUDGET_SOURCE: &str = "job_budget";

/// `MICROCENTS_PER_CENT`.
const MICROCENTS_PER_CENT: f64 = 1_000_000.0;

/// A number as a template literal writes it.
fn js_text(value: f64) -> String {
    crate::ported::js::number(value).to_string()
}

/// `startOfDay(ms)`: the start of `ms`'s local calendar day. A zone whose day does not begin
/// at midnight is read at the first minute it has, as `instantOfZoned` reads one.
pub fn start_of_day(ms: i64) -> f64 {
    let zone = crate::core::jobs::item::local_zone();
    #[expect(clippy::cast_precision_loss, reason = "a wall time in milliseconds")]
    let at = ms as f64;
    let Ok(mut parts) = desktop_schedule_rs::port::zoned_parts_of(at, zone.clone()) else {
        return at;
    };
    parts["hour"] = json!(0);
    parts["minute"] = json!(0);
    desktop_schedule_rs::port::instant_of_zoned(parts, zone).unwrap_or(at)
}

fn sum(
    connection: &Connection,
    query: &str,
    params: &[&dyn rusqlite::ToSql],
) -> rusqlite::Result<f64> {
    Ok(connection
        .query_row(query, params, |row| row.get::<_, Option<f64>>(0))
        .optional()?
        .flatten()
        .unwrap_or(0.0))
}

/// `centsOfMicrocents(total)`.
fn cents_of_microcents(microcents: f64) -> f64 {
    crate::ported::js::math_round(microcents / MICROCENTS_PER_CENT)
}

/// `sumCostCentsForItem(db, itemId)`: its runs and its side calls, a preview's left out.
pub fn sum_cost_cents_for_item(store: &Store, item_id: &str) -> Outcome<f64> {
    store.read(|connection| {
        let runs = sum(
            connection,
            "SELECT sum(runs.cost_cents) FROM runs JOIN items ON items.id = runs.item_id \
             WHERE runs.item_id = ?1 AND items.preview_at IS NULL",
            &[&item_id],
        )?;
        let side_calls = sum(
            connection,
            "SELECT sum(side_calls.cost_microcents) FROM side_calls INNER JOIN items ON items.id = side_calls.item_id \
             WHERE side_calls.item_id = ?1 AND items.preview_at IS NULL",
            &[&item_id],
        )?;
        Ok(runs + cents_of_microcents(side_calls))
    })
}

/// `sumCostCentsSince(db, sinceMs)`: every run and side call since, a preview's left out.
pub fn sum_cost_cents_since(store: &Store, since: f64) -> Outcome<f64> {
    store.read(|connection| {
        let runs = sum(
            connection,
            "SELECT sum(runs.cost_cents) FROM runs JOIN items ON items.id = runs.item_id \
             WHERE items.preview_at IS NULL AND runs.started_at >= ?1",
            &[&since],
        )?;
        let side_calls = sum(
            connection,
            "SELECT sum(side_calls.cost_microcents) FROM side_calls LEFT JOIN items ON items.id = side_calls.item_id \
             WHERE (side_calls.item_id IS NULL OR items.preview_at IS NULL) AND side_calls.started_at >= ?1",
            &[&since],
        )?;
        Ok(runs + cents_of_microcents(side_calls))
    })
}

/// `personCostCentsSince(db, personId, sinceMs)`: what the projects a person owns have spent.
pub fn person_cost_cents_since(store: &Store, person_id: &str, since: f64) -> Outcome<f64> {
    store.read(|connection| {
        let runs = sum(
            connection,
            "SELECT sum(runs.cost_cents) FROM runs INNER JOIN items ON items.id = runs.item_id \
             INNER JOIN projects ON projects.id = items.project_id \
             WHERE items.preview_at IS NULL AND projects.owner_id = ?1 AND runs.started_at >= ?2",
            &[&person_id, &since],
        )?;
        let side_calls = sum(
            connection,
            "SELECT sum(side_calls.cost_microcents) FROM side_calls LEFT JOIN items ON items.id = side_calls.item_id \
             INNER JOIN projects ON projects.id = side_calls.project_id \
             WHERE (side_calls.item_id IS NULL OR items.preview_at IS NULL) AND projects.owner_id = ?1 \
             AND side_calls.started_at >= ?2",
            &[&person_id, &since],
        )?;
        Ok(runs + cents_of_microcents(side_calls))
    })
}

/// `checkBudgetGuard(itemId)`: why a run may not go on — the item's budget spent, or the day's —
/// or `None` while both are within budget (or unset).
pub fn check_budget_guard(store: &Store, item_id: &str) -> Outcome<Option<String>> {
    let guards = crate::core::store::guards::read_guards(store)?;
    if let Some(budget) = guards.get("perItemBudgetCents").and_then(Value::as_f64) {
        let spent = sum_cost_cents_for_item(store, item_id)?;
        if spent >= budget {
            return Ok(Some(format!(
                "Per-ticket cost budget of {}¢ reached (spent {}¢ so far). Stopping — raise the per-ticket budget on the Guardrails screen to let it go on.",
                js_text(budget),
                js_text(spent)
            )));
        }
    }
    if let Some(budget) = guards.get("dailyBudgetCents").and_then(Value::as_f64) {
        let spent = sum_cost_cents_since(store, start_of_day(store.now()))?;
        if spent >= budget {
            return Ok(Some(format!(
                "Daily cost budget of {}¢ reached across all tickets (spent {}¢ today). Stopping until tomorrow, or until the daily budget is raised on the Guardrails screen.",
                js_text(budget),
                js_text(spent)
            )));
        }
    }
    Ok(None)
}

// ── The organisation's policy ──

/// `readPolicy(db)`, as far as the dispatch reads it: which backends may run, and a person's
/// daily allowance. A stored policy that is not an object is `NO_POLICY`.
pub fn read_policy(store: &Store) -> Outcome<Value> {
    let stored = store.read(|connection| {
        crate::core::repo::settings::get_setting(connection, POLICY_KEY, &Value::Null)
    })?;
    let Some(policy) = stored.as_object() else {
        return Ok(json!({ "allowedBackends": null, "perPersonDailyBudgetCents": null }));
    };
    let allowed = match policy.get("allowedBackends") {
        Some(Value::Array(backends)) => Value::Array(backends.clone()),
        _ => Value::Null,
    };
    let budget = match policy.get("perPersonDailyBudgetCents") {
        Some(Value::Number(cents)) => Value::Number(cents.clone()),
        _ => Value::Null,
    };
    Ok(json!({ "allowedBackends": allowed, "perPersonDailyBudgetCents": budget }))
}

/// `ownerOfItem(db, itemId)` (`policy/personBudget.ts`): whose day an item spends from, through its
/// project, or `None`.
pub fn owner_of_item(store: &Store, item_id: &str) -> Outcome<Option<String>> {
    let owner =
        store.read(|connection| crate::core::repo::watches::owner_of_item(connection, item_id))?;
    Ok(owner.as_str().map(str::to_owned))
}

/// `overPersonBudgetForItem(db, policy, itemId, now)`: the budget this item's owner has spent
/// today, as this database counts it, or `None` where nothing is to be enforced.
pub fn over_person_budget_for_item(
    store: &Store,
    policy: &Value,
    item_id: &str,
    now: i64,
) -> Outcome<Option<Value>> {
    let Some(budget_cents) = policy["perPersonDailyBudgetCents"].as_f64() else {
        return Ok(None);
    };
    let Some(person) = owner_of_item(store, item_id)? else {
        return Ok(None);
    };
    let spent = person_cost_cents_since(store, &person, start_of_day(now))?;
    let budget = json!({ "spentCents": crate::ported::js::number(spent), "budgetCents": crate::ported::js::number(budget_cents) });
    Ok(over_person_budget(&budget).then_some(budget))
}

/// `personDayOverspent(db, policy, item)`: the owner's day, the larger of the record's reading
/// and this database's. The record here is the local one, whose reading is this database's.
pub fn person_day_overspent(
    store: &Store,
    policy: &Value,
    item_id: &str,
    now: i64,
) -> Outcome<Option<Value>> {
    let Some(budget_cents) = policy["perPersonDailyBudgetCents"].as_f64() else {
        return Ok(None);
    };
    let Some(person) = owner_of_item(store, item_id)? else {
        return Ok(None);
    };
    let since = start_of_day(now);
    let on_the_record = person_cost_cents_since(store, &person, since)?;
    let here = person_cost_cents_since(store, &person, since)?;
    let budget = person_budget_across(budget_cents, &[on_the_record, here]);
    Ok(over_person_budget(&budget).then_some(budget))
}

/// `parkForPersonBudget(db, itemId, budget)`: the day is spent, said on the item once — while an
/// earlier word on it is still unanswered, nothing more. Whether it wrote.
pub fn park_for_person_budget(store: &Store, item_id: &str, budget: &Value) -> Outcome<bool> {
    if already_parked(store, item_id)? {
        return Ok(false);
    }
    let body = person_budget_refusal(budget);
    comments::post_comment(
        store,
        &json!({
            "itemId": item_id,
            "author": { "type": "engine" },
            "kind": "escalation",
            "mentions": [{ "type": "human" }],
            "parseBodyMentions": false,
            "body": body,
        }),
    )?;
    Ok(true)
}

/// `PERSON_BUDGET_REFUSAL_OPENING`: what `personBudgetRefusal` opens with.
const PERSON_BUDGET_REFUSAL_OPENING: &str = "Your organisation allows";

/// `alreadyParked(db, itemId)`: an escalation about the budget on the item still has an open
/// mention.
fn already_parked(store: &Store, item_id: &str) -> Outcome<bool> {
    for comment in comments::list_comments_for_item(store, item_id)? {
        if text(&comment, "kind") != "escalation"
            || !text(&comment, "body").starts_with(PERSON_BUDGET_REFUSAL_OPENING)
        {
            continue;
        }
        let mentions = comments::list_mentions_for_comment(store, text(&comment, "id"))?;
        if mentions
            .as_array()
            .is_some_and(|all| all.iter().any(|mention| text(mention, "status") == "open"))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `backendAllowed(policy, provider)` with its refusal (`disallowedBackendRefusal`).
pub fn disallowed_backend(policy: &Value, agent: &Value) -> Outcome<Option<String>> {
    let provider = text(agent, "provider");
    let Some(allowed) = policy["allowedBackends"].as_array() else {
        return Ok(None);
    };
    if provider.is_empty()
        || allowed
            .iter()
            .any(|backend| backend.as_str() == Some(provider))
    {
        return Ok(None);
    }
    let agent_name = text(agent, "name");
    let alternatives = if allowed.is_empty() {
        "Your organisation allows no backend at all, so there is nothing to move it to — ask your admin.".to_owned()
    } else {
        format!(
            "Your organisation allows {}. Point \"{agent_name}\" at one of those, or ask your admin to allow \"{provider}\".",
            listed(allowed)
        )
    };
    Ok(Some(format!(
        "\"{agent_name}\" is bound to the \"{provider}\" backend, which is not allowed by your organisation. Nothing was dispatched. {alternatives}"
    )))
}

/// `listed(names)`: "a", or "a, b and c".
fn listed(names: &[Value]) -> String {
    let quoted: Vec<String> = names
        .iter()
        .map(|name| format!("\"{}\"", eo_js::Js::of(name).to_js_string()))
        .collect();
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, init)) => format!("{} and {last}", init.join(", ")),
        None => "undefined".to_owned(),
    }
}

/// `overPersonBudget(budget)`: the day's spend has reached the ceiling.
fn over_person_budget(budget: &Value) -> bool {
    budget["spentCents"].as_f64().unwrap_or(f64::NAN)
        >= budget["budgetCents"].as_f64().unwrap_or(f64::NAN)
}

/// `personBudgetAcross(budgetCents, readings)`: the larger of the readings, nought at least.
pub(crate) fn person_budget_across(budget_cents: f64, readings: &[f64]) -> Value {
    let spent = readings.iter().copied().fold(0.0_f64, |most, reading| {
        if most.is_nan() || reading.is_nan() {
            f64::NAN
        } else {
            most.max(reading)
        }
    });
    json!({ "spentCents": crate::ported::js::number(spent), "budgetCents": crate::ported::js::number(budget_cents) })
}

/// `personBudgetRefusal(budget)`.
pub fn person_budget_refusal(budget: &Value) -> String {
    let ceiling = money(budget["budgetCents"].as_f64().unwrap_or(f64::NAN));
    let spent = money(budget["spentCents"].as_f64().unwrap_or(f64::NAN));
    format!(
        "{PERSON_BUDGET_REFUSAL_OPENING} {ceiling} of work a day per person, and today has reached it (spent {spent}). Nothing was dispatched for this item, and nothing else of yours will start until the day turns over or your admin raises the budget."
    )
}

/// `moneyLabel(cents)`: cents under a dollar, whole dollars, or dollars to the cent.
fn money(cents: f64) -> String {
    if cents < 100.0 {
        return format!("{}¢", js_text(cents));
    }
    let dollars = cents / 100.0;
    if dollars.is_finite() && dollars.fract() == 0.0 {
        format!("${}", js_text(dollars))
    } else {
        format!("${}", to_fixed_2(dollars))
    }
}

/// `x.toFixed(2)`: the nearest multiple of 0.01, the larger on an exact tie.
fn to_fixed_2(x: f64) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return js_text(x);
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let exact = format!("{:.60}", x.abs());
    let point = exact.find('.').unwrap_or(exact.len());
    let tail = exact.get(point + 3..).unwrap_or("");
    let rounded = if tail.starts_with('5') && tail[1..].bytes().all(|byte| byte == b'0') {
        let mut digits: Vec<u8> = exact[..point + 3]
            .bytes()
            .filter(u8::is_ascii_digit)
            .collect();
        let mut index = digits.len();
        loop {
            if index == 0 {
                digits.insert(0, b'1');
                break;
            }
            index -= 1;
            if digits[index] == b'9' {
                digits[index] = b'0';
            } else {
                digits[index] += 1;
                break;
            }
        }
        let digits = String::from_utf8_lossy(&digits).into_owned();
        let (whole, fraction) = digits.split_at(digits.len() - 2);
        format!("{whole}.{fraction}")
    } else {
        format!("{:.2}", x.abs())
    };
    format!("{sign}{rounded}")
}

// ── A job occurrence's budget (`jobs/budget.ts`) ──

/// `occurrenceOverBudget(db, itemId)`: the job an occurrence's item was filed by has a budget per
/// occurrence, and the item's runs have reached it. `{ jobId, jobName, ownerId, projectId,
/// pausedAt, budgetCents, spentCents }`.
pub fn occurrence_over_budget(store: &Store, item_id: &str) -> Outcome<Option<Value>> {
    let job = store.read(|connection| {
        let job_id: Option<String> = connection
            .query_row(
                "SELECT job_id FROM job_occurrences WHERE item_id = ?1 AND status = 'fired' \
                 ORDER BY due_at, id LIMIT 1",
                [item_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(job_id) = job_id else {
            return Ok(None);
        };
        connection
            .query_row(
                "SELECT id, name, owner_id, project_id, paused_at, budget_per_occurrence_cents, deleted_at \
                 FROM jobs WHERE id = ?1",
                [&job_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<f64>>(4)?,
                        row.get::<_, Option<f64>>(5)?,
                        row.get::<_, Option<f64>>(6)?,
                    ))
                },
            )
            .optional()
    })?;
    let Some((id, name, owner, project, paused_at, budget, deleted_at)) = job else {
        return Ok(None);
    };
    let Some(budget) = budget else {
        return Ok(None);
    };
    if deleted_at.is_some() {
        return Ok(None);
    }
    let spent = sum_cost_cents_for_item(store, item_id)?;
    if spent < budget {
        return Ok(None);
    }
    Ok(Some(json!({
        "jobId": id,
        "jobName": name,
        "ownerId": owner,
        "projectId": project,
        "pausedAt": paused_at,
        "budgetCents": crate::ported::js::number(budget),
        "spentCents": crate::ported::js::number(spent),
    })))
}

/// `budgetRefusal(trip)`.
pub fn budget_refusal(trip: &Value) -> String {
    format!(
        "\"{}\" allows {}¢ for one occurrence and the runs on this item have reached it (spent {}¢). Nothing more was dispatched for it, and the job is paused so the next occurrence does not spend the same again. Resume the job once you have raised the budget or decided the spend was worth it.",
        text(trip, "jobName"),
        trip["budgetCents"],
        trip["spentCents"]
    )
}

/// `pauseForBudget(db, trip, item)`: the job paused for its budget, and its owner told, in one
/// transaction (`messageJobOwnerAboutItem`): here, or, on an item the organisation's record holds,
/// by a `sendMessage` command queued for the record (F2), which the device record's next drain
/// hands over.
pub fn pause_for_budget(store: &Store, trip: &Value, item: &Value) -> Outcome<()> {
    if !trip["pausedAt"].is_null() {
        return Ok(());
    }
    let item_id = text(item, "id").to_owned();
    let now = store.now();
    let job_id = text(trip, "jobId").to_owned();
    let body = format!(
        "\"{}\" is paused: {} has spent {}¢ of the {}¢ this job allows one occurrence, so nothing more was dispatched for it. Resume the job when you have decided what to do about the budget.",
        text(trip, "jobName"),
        text(item, "key"),
        trip["spentCents"],
        trip["budgetCents"]
    );
    // `jobOwnerMessage(job, body, { source })`.
    let message = json!({
        "recipientId": trip["ownerId"],
        "projectId": trip["projectId"],
        "jobId": job_id,
        "source": JOB_BUDGET_SOURCE,
        "body": body,
        "options": null,
    });
    let replica = store.is_replica(Some(&item_id));
    store.begin()?;
    let done = (|| {
        store.write(|connection| {
            connection.execute(
                "UPDATE jobs SET paused_at = ?2, paused_reason = 'budget', updated_at = ?3 WHERE id = ?1",
                (&job_id, now, now),
            )
        })?;
        if replica {
            let command = json!({
                "kind": "sendMessage",
                "id": store.new_id(),
                "itemId": item_id,
                "messageId": store.new_id(),
                "message": message,
            });
            crate::core::record::queue::enqueue_command(store, &command, &item_id, now)
        } else {
            messages::send_message(store, &message, None).map(|_| ())
        }
    })();
    store.end(done.is_ok())?;
    done
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::*;
    use crate::core::store::Recorder;
    use crate::ported::write::{Asked, Pusher, Writer};

    struct Nowhere;

    impl Pusher for Nowhere {
        fn push(&self, _: &str, _: Value) {}
        fn effect(&self, _: Value) {}
        fn ask(&self, question: &str, _: Value) -> Asked {
            panic!("{question} was asked")
        }
        fn forward(&self, request: crate::router::Request) -> crate::router::Answer {
            panic!("{} was handed back", request.channel)
        }
    }

    const SCHEMA: &str = "
        CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
        CREATE TABLE projects (id TEXT PRIMARY KEY, owner_id TEXT);
        CREATE TABLE item_types (id TEXT PRIMARY KEY, slug TEXT, label TEXT, container INTEGER);
        CREATE TABLE item_extensions (item_id TEXT, extension TEXT, data TEXT);
        CREATE TABLE items (id TEXT PRIMARY KEY, project_id TEXT, preview_at INTEGER, key TEXT DEFAULT 'SC-1',
            type_id TEXT DEFAULT 't', parent_id TEXT, workspace_id TEXT, title TEXT DEFAULT '', body TEXT DEFAULT '',
            spec TEXT DEFAULT '{}', pipeline_id TEXT, step_id TEXT, pipeline_version_id TEXT, priority INTEGER DEFAULT 0,
            archived_at INTEGER, held_at INTEGER, trial_at INTEGER, created_by TEXT, assignee_id TEXT,
            created_at INTEGER DEFAULT 0, updated_at INTEGER DEFAULT 0);
        INSERT INTO item_types VALUES ('t', 'story', 'Story', 0);
        CREATE TABLE runs (id TEXT PRIMARY KEY, item_id TEXT NOT NULL, cost_cents REAL, started_at INTEGER);
        CREATE TABLE side_calls (id TEXT PRIMARY KEY, item_id TEXT, project_id TEXT, cost_microcents INTEGER, started_at INTEGER);
    ";

    /// A database of its own, removed when dropped.
    struct File(std::path::PathBuf);

    impl File {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("eo-budgets-{}-{name}.db", std::process::id()));
            let _ = std::fs::remove_file(&path);
            rusqlite::Connection::open(&path)
                .and_then(|connection| connection.execute_batch(SCHEMA))
                .expect("the schema");
            Self(path)
        }

        fn store(&self, now: i64) -> Store {
            let connection = rusqlite::Connection::open(&self.0).expect("the database");
            let writer = Writer::from_connection(
                connection,
                Arc::new(crate::core::ManualClock::new(now)),
                Arc::new(Nowhere),
            )
            .expect("a writer");
            Store::new(Arc::new(writer), Rc::new(Recorder::default()))
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    const NOW: i64 = 1_793_610_000_000;

    fn seed(store: &Store, statements: &str) {
        store
            .write(|connection| connection.execute_batch(statements))
            .expect("seeded");
    }

    #[test]
    fn a_replica_s_budget_pause_queues_its_message_for_the_record() {
        let file = File::new("replica-pause");
        let store = file
            .store(NOW)
            .with_replicas(Rc::new(|item: Option<&str>| item == Some("held")));
        seed(
            &store,
            "CREATE TABLE jobs (id TEXT PRIMARY KEY, paused_at INTEGER, paused_reason TEXT, updated_at INTEGER);
             CREATE TABLE record_commands (id TEXT PRIMARY KEY, kind TEXT, item_id TEXT, payload TEXT,
                 created_at INTEGER, attempts INTEGER, last_error TEXT);
             INSERT INTO jobs VALUES ('j', NULL, NULL, 0);",
        );
        let trip = json!({ "jobId": "j", "jobName": "Nightly", "ownerId": "p1", "projectId": "pr",
            "pausedAt": null, "spentCents": 7, "budgetCents": 5 });
        pause_for_budget(&store, &trip, &json!({ "id": "held", "key": "SC-9" })).expect("paused");
        let (paused, reason, kind, item, payload) = store
            .read(|connection| {
                connection.query_row(
                    "SELECT jobs.paused_at, jobs.paused_reason, c.kind, c.item_id, c.payload FROM jobs, record_commands c",
                    [],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, String>(4)?)),
                )
            })
            .expect("one pause and one command");
        assert_eq!(
            (paused, reason.as_str(), kind.as_str(), item.as_str()),
            (NOW, "budget", "sendMessage", "held")
        );
        let payload: Value = serde_json::from_str(&payload).expect("a command");
        assert_eq!(payload["itemId"], "held");
        assert_eq!(
            payload["message"],
            json!({ "recipientId": "p1", "projectId": "pr", "jobId": "j", "source": "job_budget",
                "body": "\"Nightly\" is paused: SC-9 has spent 7¢ of the 5¢ this job allows one occurrence, so nothing more was dispatched for it. Resume the job when you have decided what to do about the budget.",
                "options": null })
        );
    }

    #[test]
    fn a_day_starts_at_its_local_midnight() {
        let start = start_of_day(NOW);
        #[expect(clippy::cast_precision_loss, reason = "a wall time in milliseconds")]
        let now = NOW as f64;
        assert!(start <= now && now - start < 86_400_000.0);
        #[expect(clippy::cast_possible_truncation, reason = "a whole millisecond")]
        let again = start_of_day(start as i64);
        assert!((again - start).abs() < f64::EPSILON);
    }

    #[test]
    fn the_item_s_budget_and_the_day_s_are_spent_and_said_so() {
        let file = File::new("guard");
        let store = file.store(NOW);
        // The daily default is 5000¢: nothing is spent, so nothing stops.
        assert_eq!(check_budget_guard(&store, "a"), Ok(None));
        seed(
            &store,
            &format!(
                "INSERT INTO items (id, project_id, preview_at) VALUES ('a', NULL, NULL), ('p', NULL, 1);
                 INSERT INTO runs VALUES ('r1', 'a', 4, {NOW}), ('r2', 'p', 900, {NOW});
                 INSERT INTO side_calls VALUES ('s1', 'a', NULL, 1500000, {NOW});
                 INSERT INTO app_settings VALUES ('engine.guards', '{{\"perItemBudgetCents\":5}}', 0);"
            ),
        );
        // A preview's spend is no item's: 4¢ and 1.5¢ rounded once, against 5¢.
        assert_eq!(sum_cost_cents_for_item(&store, "a"), Ok(6.0));
        assert_eq!(sum_cost_cents_for_item(&store, "p"), Ok(0.0));
        assert_eq!(
            check_budget_guard(&store, "a"),
            Ok(Some("Per-ticket cost budget of 5¢ reached (spent 6¢ so far). Stopping — raise the per-ticket budget on the Guardrails screen to let it go on.".into()))
        );
        seed(
            &store,
            "UPDATE app_settings SET value = '{\"perItemBudgetCents\":null,\"dailyBudgetCents\":6}';",
        );
        assert_eq!(
            check_budget_guard(&store, "b"),
            Ok(Some("Daily cost budget of 6¢ reached across all tickets (spent 6¢ today). Stopping until tomorrow, or until the daily budget is raised on the Guardrails screen.".into()))
        );
    }

    #[test]
    fn a_person_s_day_is_their_projects_and_said_in_money() {
        let file = File::new("person");
        let store = file.store(NOW);
        seed(
            &store,
            &format!(
                "INSERT INTO projects VALUES ('mine', 'anna'), ('kept', NULL);
                 INSERT INTO items (id, project_id, preview_at) VALUES ('a', 'mine', NULL), ('k', 'kept', NULL);
                 INSERT INTO runs VALUES ('r1', 'a', 1250, {NOW}), ('r2', 'k', 9000, {NOW});"
            ),
        );
        // No policy: nothing to enforce.
        let none = read_policy(&store).expect("the policy");
        assert_eq!(
            over_person_budget_for_item(&store, &none, "a", NOW),
            Ok(None)
        );
        seed(
            &store,
            "INSERT INTO app_settings VALUES ('policy.published', '{\"allowedBackends\":[\"claude\"],\"perPersonDailyBudgetCents\":1000}', 0);",
        );
        let policy = read_policy(&store).expect("the policy");
        let over = over_person_budget_for_item(&store, &policy, "a", NOW).expect("read");
        assert_eq!(
            over,
            Some(json!({ "spentCents": 1250, "budgetCents": 1000 }))
        );
        // A kept project has nobody's day to spend from.
        assert_eq!(
            over_person_budget_for_item(&store, &policy, "k", NOW),
            Ok(None)
        );
        assert_eq!(
            person_day_overspent(&store, &policy, "a", NOW).expect("read"),
            over
        );
        assert_eq!(
            person_budget_refusal(&json!({ "spentCents": 1250, "budgetCents": 1000 })),
            "Your organisation allows $10 of work a day per person, and today has reached it (spent $12.50). Nothing was dispatched for this item, and nothing else of yours will start until the day turns over or your admin raises the budget."
        );
        assert_eq!(
            disallowed_backend(&policy, &json!({ "name": "Implementer", "provider": "codex" })),
            Ok(Some("\"Implementer\" is bound to the \"codex\" backend, which is not allowed by your organisation. Nothing was dispatched. Your organisation allows \"claude\". Point \"Implementer\" at one of those, or ask your admin to allow \"codex\".".into()))
        );
        assert_eq!(
            disallowed_backend(
                &policy,
                &json!({ "name": "Reviewer", "provider": "claude" })
            ),
            Ok(None)
        );
    }

    #[test]
    fn money_is_cents_under_a_dollar_then_dollars() {
        assert_eq!(money(99.0), "99¢");
        assert_eq!(money(100.0), "$1");
        assert_eq!(money(1005.0), "$10.05");
        assert_eq!(to_fixed_2(0.125), "0.13");
        assert_eq!(
            listed(&[json!("a"), json!("b"), json!("c")]),
            "\"a\", \"b\" and \"c\""
        );
    }
}
