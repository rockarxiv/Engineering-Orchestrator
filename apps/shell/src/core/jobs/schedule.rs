//! Catching a schedule up (`jobs/catchUp.ts`, EO-306): every occurrence that has come round
//! since the last one EO decided about is fired, or skipped out loud — paused, the previous item
//! still open, or missed beyond the grace — each skip a message to the job's owner (EO-729).
//!
//! What is due is computed from the wall clock (rust/CORE.md §4, "Sleep/wake"): the sweep's
//! `now` is [`crate::core::Clock::now_ms`], never a timer's count, so a machine that slept
//! through 08:00 finds the 08:00 occurrence due at its first sweep after the wake, and judges its
//! grace against the hour it was asleep.

use serde_json::Value;

use super::fire::{self, FireOptions, Tx};
use super::rows::{self, Fallible, Job, NewOccurrence, SKIP_OFFER_OPTIONS, broken, source};

/// `MAX_OCCURRENCES_PER_TICK`.
const MAX_OCCURRENCES_PER_TICK: usize = 500;

/// What one job's catch-up did (`JobCatchUpResult`), as job ids per occurrence.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CaughtUp {
    pub fired: usize,
    pub skipped: usize,
}

/// `JobSkipReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    Paused,
    PreviousStillOpen,
    OfflineBeyondGrace,
}

impl Skip {
    fn phrase(self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::PreviousStillOpen => "previous still open",
            Self::OfflineBeyondGrace => "offline beyond grace",
        }
    }
}

/// `compileSchedule(trigger.schedule)`: the fields, or the problem.
fn compile(schedule: &Value) -> Fallible<Result<Value, String>> {
    let compiled = desktop_schedule_rs::port::compile_schedule(schedule.clone())
        .map_err(broken)?
        .0;
    if compiled["ok"] == true {
        Ok(Ok(compiled["fields"].clone()))
    } else {
        Ok(Err(compiled["problem"]
            .as_str()
            .unwrap_or_default()
            .to_owned()))
    }
}

/// `dueSince(fields, trigger, since, now)`: every occurrence strictly after `since` and no later
/// than `now`, oldest first, at most [`MAX_OCCURRENCES_PER_TICK`].
pub fn due_since(fields: &Value, zone: &str, since: f64, now: f64) -> Fallible<Vec<f64>> {
    let mut due = Vec::new();
    let mut cursor = since;
    while due.len() < MAX_OCCURRENCES_PER_TICK {
        let next = desktop_schedule_rs::port::next_occurrence_after(
            fields.clone(),
            cursor,
            zone.to_owned(),
        )
        .map_err(broken)?;
        let Some(next) = next.as_f64() else {
            break;
        };
        if next > now {
            break;
        }
        due.push(next);
        cursor = next;
    }
    Ok(due)
}

/// `catchUpJob(db, job, { now })`. `replica` is the backend's `isProjectReplica` for the job's
/// project, asked before the transaction.
/// The occurrences `catchUpJob` would consider for this job at `now`: `dueSince(compiled,
/// trigger, startingFrom(db, job), now)`; none where its schedule does not compile.
pub fn due_for(connection: &rusqlite::Connection, job: &Job, now: f64) -> Fallible<Vec<f64>> {
    let Ok(fields) = compile(&job.trigger["schedule"])? else {
        return Ok(Vec::new());
    };
    let zone = job.trigger["timeZone"].as_str().unwrap_or_default();
    let since = rows::latest_occurrence(connection, &job.id)?
        .map_or(job.created_at, |latest| latest.due_at);
    due_since(&fields, zone, since, now)
}

pub fn catch_up_job(
    tx: &mut Tx<'_>,
    job: &Job,
    replica: bool,
    entry_verdicts: Option<&super::entry::Verdicts>,
) -> Fallible<CaughtUp> {
    let mut result = CaughtUp::default();
    if job.kind() != "schedule" {
        return Ok(result);
    }
    let now = tx.now_f64();
    let zone = job.trigger["timeZone"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let fields = match compile(&job.trigger["schedule"])? {
        Ok(fields) => fields,
        Err(problem) => {
            report_unreadable(tx, job, &problem)?;
            return Ok(result);
        }
    };
    let since = rows::latest_occurrence(tx.connection, &job.id)?
        .map_or(job.created_at, |latest| latest.due_at);
    for due_at in due_since(&fields, &zone, since, now)? {
        if job.paused() {
            skip(tx, job, &zone, due_at, Skip::Paused, None)?;
            result.skipped += 1;
            continue;
        }
        if let Some(open) = previous_item_still_open(tx, job)? {
            skip(tx, job, &zone, due_at, Skip::PreviousStillOpen, Some(&open))?;
            result.skipped += 1;
            continue;
        }
        if beyond_grace(job, due_at, now) {
            skip(tx, job, &zone, due_at, Skip::OfflineBeyondGrace, None)?;
            result.skipped += 1;
            continue;
        }
        let fired = fire::fire_job(
            tx,
            job,
            replica,
            &FireOptions {
                due_at,
                entry_verdicts: entry_verdicts.cloned(),
                ..FireOptions::default()
            },
        )?;
        if fired.item_id.is_some() && fired.recorded {
            result.fired += 1;
        }
    }
    Ok(result)
}

/// `beyondGrace`.
fn beyond_grace(job: &Job, due_at: f64, now: f64) -> bool {
    let grace = job.trigger["catchUpWithinMinutes"]
        .as_f64()
        .unwrap_or_default();
    now - due_at > grace * 60_000.0
}

/// `previousItemStillOpen`: the key of the item the last firing filed, if it has not finished.
fn previous_item_still_open(tx: &Tx<'_>, job: &Job) -> Fallible<Option<String>> {
    let Some(previous) = rows::latest_occurrence_with_status(tx.connection, &job.id, "fired")?
    else {
        return Ok(None);
    };
    let Some(item_id) = previous.item_id else {
        return Ok(None);
    };
    let Some(item) = rows::item_state(tx.connection, &item_id)? else {
        return Ok(None);
    };
    if item.archived {
        return Ok(None);
    }
    if item.step_id.is_none() {
        return Ok(Some(item.key));
    }
    Ok((!rows::on_terminal_step(tx.connection, &item)?).then_some(item.key))
}

/// `skip`: the message first (an offer is named on the row), then the `skipped` occurrence; a
/// pause is said once.
fn skip(
    tx: &mut Tx<'_>,
    job: &Job,
    zone: &str,
    due_at: f64,
    reason: Skip,
    blocker: Option<&str>,
) -> Fallible<()> {
    let offered = reason == Skip::OfflineBeyondGrace;
    let body = sentence_for(job, zone, due_at, reason, tx.now_f64(), blocker)?;
    let speak = reason != Skip::Paused || !already_said_paused(tx, job)?;
    let message = if speak {
        Some(tx.message(
            job,
            &body,
            source::SKIPPED,
            offered.then_some(&SKIP_OFFER_OPTIONS[..]),
            false,
        )?)
    } else {
        None
    };
    tx.occurrence(&NewOccurrence {
        job_id: &job.id,
        due_at,
        status: "skipped",
        fired_at: None,
        reason: Some(reason.phrase()),
        item_id: None,
        offer_comment_id: if offered { message.as_deref() } else { None },
    })?;
    Ok(())
}

/// `sentenceFor`.
pub fn sentence_for(
    job: &Job,
    zone: &str,
    due_at: f64,
    reason: Skip,
    now: f64,
    blocker: Option<&str>,
) -> Fallible<String> {
    let when = describe_due(due_at, now, zone)?;
    let name = &job.name;
    Ok(match reason {
        Skip::Paused => format!(
            "\"{name}\" is paused, so nothing was filed for {when}. Occurrences are recorded while it is paused and not run; resume it and the next one runs as usual."
        ),
        Skip::PreviousStillOpen => {
            let still = blocker.map_or_else(
                || "the item it filed last time".to_owned(),
                |key| format!("{key}, which it filed last time,"),
            );
            format!(
                "\"{name}\" was skipped: {still} is still open, so nothing new was filed for {when}. Finish it and the next occurrence runs as usual."
            )
        }
        Skip::OfflineBeyondGrace => {
            let grace = job.trigger["catchUpWithinMinutes"]
                .as_f64()
                .unwrap_or_default();
            let missed = if grace == 0.0 {
                format!("EO was not open at {when}.")
            } else {
                format!(
                    "EO was not open within {} of {when}.",
                    describe_grace(grace)
                )
            };
            format!("\"{name}\" was skipped: {missed} Run it now?")
        }
    })
}

/// `describeDue`: "08:00", or "08:00 on 2026-09-07" when it was not today, in the job's zone.
fn describe_due(due_at: f64, now: f64, zone: &str) -> Fallible<String> {
    let clock =
        desktop_schedule_rs::port::format_zoned_clock(due_at, zone.to_owned()).map_err(broken)?;
    let due = desktop_schedule_rs::port::zoned_parts_of(due_at, zone.to_owned()).map_err(broken)?;
    let today = desktop_schedule_rs::port::zoned_parts_of(now, zone.to_owned()).map_err(broken)?;
    let same = ["year", "month", "day"]
        .iter()
        .all(|part| due[*part] == today[*part]);
    if same {
        return Ok(clock);
    }
    #[allow(clippy::cast_possible_truncation)]
    let field = |name: &str| due[name].as_f64().unwrap_or_default() as i64;
    Ok(format!(
        "{clock} on {:04}-{:02}-{:02}",
        field("year"),
        field("month"),
        field("day")
    ))
}

/// `describeGrace`: "3 hours", "90 minutes", "an hour".
fn describe_grace(minutes: f64) -> String {
    let number = |x: f64| crate::ported::js::number(x).to_string();
    if minutes % 60.0 != 0.0 {
        return format!("{} minutes", number(minutes));
    }
    let hours = minutes / 60.0;
    if hours == 1.0 {
        "an hour".to_owned()
    } else {
        format!("{} hours", number(hours))
    }
}

/// `alreadySaidPaused`: the newest occurrence is a paused skip.
fn already_said_paused(tx: &Tx<'_>, job: &Job) -> Fallible<bool> {
    Ok(
        rows::latest_occurrence(tx.connection, &job.id)?.is_some_and(|latest| {
            latest.status == "skipped" && latest.reason.as_deref() == Some("paused")
        }),
    )
}

/// `reportUnreadable`: a schedule EO cannot read, said once.
fn report_unreadable(tx: &mut Tx<'_>, job: &Job, problem: &str) -> Fallible<()> {
    let latest = rows::latest_occurrence(tx.connection, &job.id)?;
    if latest.is_some_and(|latest| {
        latest.status == "failed" && latest.reason.as_deref() == Some(problem)
    }) {
        return Ok(());
    }
    let now = tx.now_f64();
    tx.occurrence(&NewOccurrence {
        job_id: &job.id,
        due_at: now,
        status: "failed",
        fired_at: Some(now),
        reason: Some(problem),
        item_id: None,
        offer_comment_id: None,
    })?;
    tx.message(
        job,
        &format!(
            "\"{}\" has a schedule EO cannot read, so nothing is being filed for it. {problem}",
            job.name
        ),
        source::FAILED,
        None,
        false,
    )?;
    Ok(())
}

/// `jobsWithModuleRules`: whether any schedule job files onto a pipeline with a `module` entry
/// rule for what it files. The TypeScript runs those rules' checks before the sweep
/// (`catchUpEntryVerdicts`); here they refuse (`item.rs`), and this is what says so in the log.
pub fn has_module_rules(connection: &rusqlite::Connection, jobs: &[Job]) -> Fallible<bool> {
    for job in jobs.iter().filter(|job| job.kind() == "schedule") {
        let (Some(pipeline_id), Some(template)) = (&job.pipeline_id, &job.template) else {
            continue;
        };
        let Some(rules) = rows::one(
            connection,
            "SELECT entry_rules FROM pipelines WHERE id = ?1",
            &[rows::text(pipeline_id)],
        )?
        else {
            continue;
        };
        let rules =
            super::versions::entry_rules_of(Some(&super::versions::json_column(&rules[0])?))
                .unwrap_or_default();
        let Ok(item_type) = super::item::resolve_item_type(
            connection,
            job.project_id.as_deref(),
            template["type"].as_str().unwrap_or_default(),
        )?
        else {
            continue;
        };
        let checks =
            entryrules_rs::port::module_entry_checks(Value::Array(rules), item_type.qualified)
                .map_err(broken)?;
        if checks.as_array().is_some_and(|checks| !checks.is_empty()) {
            return Ok(true);
        }
    }
    Ok(false)
}
