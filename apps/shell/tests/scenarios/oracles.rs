//! The oracles of rust/CORE.md §3.5, over a recorded timeline alone: the same checks as
//! `apps/desktop/src/main/testing/scenarios/oracles.ts`, line for line, so whichever core
//! recorded a timeline is held to the same invariants of CLAUDE.md.
//!
//! - **1:** an item's `step_id` changes only with a new `transitions` row for that item, to
//!   that step, in the same observation.
//! - **3:** no `run_events` row is changed, none is removed except with its item, and a run's
//!   rows are numbered without gaps.
//! - **8:** a run that ends other than in success, on an item that did not move, leaves a
//!   comment on the item or a message made since the run started, or another run on the item
//!   carries the work on, or EO has persisted that it will (`promised_restart`); a run that ends
//!   awaiting input leaves an open mention on its item.
//! - **9:** no process started for a run awaiting input is alive.
//! - **10:** at most one run is `running` outside the system agent's.

use std::collections::{BTreeMap, BTreeSet};

use super::model::{Observation, Row, Timeline, number, text};

type Tables = BTreeMap<String, BTreeMap<String, Row>>;

const CONCURRENCY: usize = 1;
const ENDED_UNWELL: [&str; 3] = ["failed", "cancelled", "orphaned"];

fn key_of(row: &Row, columns: &[String]) -> String {
    let values: Vec<serde_json::Value> = columns
        .iter()
        .map(|column| match super::model::cell(row, column) {
            None => serde_json::Value::Null,
            Some(super::model::Cell::Integer(value)) => serde_json::Value::from(*value),
            Some(super::model::Cell::Real(value)) => serde_json::Value::from(*value),
            Some(super::model::Cell::Text(value)) => serde_json::Value::from(value.as_str()),
        })
        .collect();
    serde_json::Value::Array(values).to_string()
}

fn rows<'a>(tables: &'a Tables, table: &str) -> Vec<&'a Row> {
    tables
        .get(table)
        .map(|contents| contents.values().collect())
        .unwrap_or_default()
}

/// Every complaint, as `step <n>: invariant <k>: <what>`; empty when the timeline keeps them all.
pub fn check_timeline(timeline: &Timeline) -> Vec<String> {
    let mut failures = Vec::new();
    let mut tables: Tables = timeline
        .keys
        .keys()
        .map(|table| (table.clone(), BTreeMap::new()))
        .collect();
    for observation in &timeline.observations {
        let previous = tables.clone();
        apply(&mut tables, &timeline.keys, observation);
        let mut said = |invariant: u8, what: String| {
            failures.push(format!(
                "step {}: invariant {invariant}: {what}",
                observation.step
            ));
        };
        invariant_1(observation, &mut said);
        invariant_3(observation, &previous, &tables, &mut said);
        invariant_8(observation, &tables, &mut said);
        invariant_9(observation, &tables, &mut said);
        invariant_10(&tables, &mut said);
    }
    failures
}

fn apply(tables: &mut Tables, keys: &BTreeMap<String, Vec<String>>, observation: &Observation) {
    let id = vec!["id".to_owned()];
    for (table, change) in &observation.tables {
        let columns = keys.get(table).unwrap_or(&id);
        let contents = tables.entry(table.clone()).or_default();
        for row in &change.removed {
            contents.remove(&key_of(row, columns));
        }
        for change in &change.changed {
            contents.insert(key_of(&change.after, columns), change.after.clone());
        }
        for row in &change.added {
            contents.insert(key_of(row, columns), row.clone());
        }
    }
}

fn invariant_1(observation: &Observation, said: &mut impl FnMut(u8, String)) {
    let moves: Vec<&Row> = observation
        .tables
        .get("transitions")
        .map(|delta| delta.added.iter().collect())
        .unwrap_or_default();
    let Some(items) = observation.tables.get("items") else {
        return;
    };
    for change in &items.changed {
        let (before, after) = (
            text(&change.before, "step_id"),
            text(&change.after, "step_id"),
        );
        if before == after {
            continue;
        }
        let moved = moves.iter().any(|transition| {
            text(transition, "item_id") == text(&change.after, "id")
                && text(transition, "to_step_id") == after
        });
        if !moved {
            said(
                1,
                format!(
                    "item {} moved {} → {} with no transition recorded",
                    text(&change.after, "id").unwrap_or("?"),
                    before.unwrap_or("null"),
                    after.unwrap_or("null")
                ),
            );
        }
    }
}

fn invariant_3(
    observation: &Observation,
    previous: &Tables,
    tables: &Tables,
    said: &mut impl FnMut(u8, String),
) {
    let Some(change) = observation.tables.get("run_events") else {
        return;
    };
    let describe = |row: &Row| {
        format!(
            "{}/{}",
            text(row, "run_id").unwrap_or("?"),
            number(row, "seq").unwrap_or(-1.0)
        )
    };
    for changed in &change.changed {
        said(
            3,
            format!("run_events row {} was changed", describe(&changed.before)),
        );
    }
    let runs_before: BTreeMap<&str, &Row> = rows(previous, "runs")
        .into_iter()
        .filter_map(|run| text(run, "id").map(|id| (id, run)))
        .collect();
    let items_now: BTreeSet<&str> = rows(tables, "items")
        .into_iter()
        .filter_map(|item| text(item, "id"))
        .collect();
    for row in &change.removed {
        let run = text(row, "run_id").and_then(|id| runs_before.get(id));
        let item_remains = run
            .and_then(|run| text(run, "item_id"))
            .is_some_and(|item| items_now.contains(item));
        if run.is_none() || item_remains {
            said(
                3,
                format!(
                    "run_events row {} was removed while its item remains",
                    describe(row)
                ),
            );
        }
    }
    let mut seqs: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for row in rows(tables, "run_events") {
        seqs.entry(text(row, "run_id").unwrap_or("?").to_owned())
            .or_default()
            .push(number(row, "seq").unwrap_or(-1.0));
    }
    for (run, mut numbers) in seqs {
        numbers.sort_by(f64::total_cmp);
        if numbers.windows(2).any(|pair| pair[1] != pair[0] + 1.0) {
            let listed: Vec<String> = numbers.iter().map(f64::to_string).collect();
            said(
                3,
                format!(
                    "run {run}'s events are not numbered without gaps: {}",
                    listed.join(",")
                ),
            );
        }
    }
}

fn invariant_8(observation: &Observation, tables: &Tables, said: &mut impl FnMut(u8, String)) {
    let moved: BTreeSet<&str> = observation
        .tables
        .get("transitions")
        .map(|delta| {
            delta
                .added
                .iter()
                .filter_map(|row| text(row, "item_id"))
                .collect()
        })
        .unwrap_or_default();
    let comments = rows(tables, "comments");
    let messages = rows(tables, "messages");
    let mentions = rows(tables, "comment_mentions");
    let runs = rows(tables, "runs");
    let settings = rows(tables, "app_settings");
    let Some(changes) = observation.tables.get("runs") else {
        return;
    };
    for change in &changes.changed {
        let (before, after) = (&change.before, &change.after);
        let status = text(after, "status").unwrap_or("");
        if text(before, "status") == Some(status) {
            continue;
        }
        let id = text(after, "id").unwrap_or("?");
        let item = text(after, "item_id");
        let since = number(after, "started_at")
            .or_else(|| number(after, "created_at"))
            .unwrap_or(0.0);
        if status == "awaiting_input" {
            let asked = comments.iter().any(|comment| {
                text(comment, "item_id") == item
                    && mentions.iter().any(|mention| {
                        text(mention, "comment_id") == text(comment, "id")
                            && text(mention, "status") == Some("open")
                    })
            });
            if !asked {
                said(
                    8,
                    format!("run {id} is awaiting input with no open mention on its item"),
                );
            }
            continue;
        }
        if !ENDED_UNWELL.contains(&status) || item.is_some_and(|item| moved.contains(item)) {
            continue;
        }
        let told = comments.iter().any(|comment| {
            text(comment, "item_id") == item
                && number(comment, "created_at").unwrap_or(-1.0) >= since
        }) || messages
            .iter()
            .any(|message| number(message, "created_at").unwrap_or(-1.0) >= since);
        let carried_on = runs.iter().any(|run| {
            text(run, "id") != Some(id)
                && text(run, "item_id") == item
                && number(run, "started_at").unwrap_or(-1.0) >= since
                && !ENDED_UNWELL.contains(&text(run, "status").unwrap_or(""))
        });
        if !told && !carried_on && !promised_restart(&settings, id) {
            said(
                8,
                format!("run {id} ended {status} and nothing was said on its item or in a message"),
            );
        }
    }
}

/// Whether a stopped run is promised a continuation EO has persisted: named in
/// `engine.forced-restarts` (`persistForcedRestart` in supervisor/runSupervisor.ts).
///
/// "Stop agents and close" persists EO's pause and then cancels each run with the intent to
/// carry it on, written before the run's row ends; a backend that did not come back from a sleep
/// is stopped the same way. Nothing is said on the item, because nothing about the work has
/// changed: the person chose the stop in a question that told them EO stays paused and each
/// agent carries on where it left off, and the intent is what `restartForcedRuns` reads to carry
/// the run on in its own thread once EO runs again. Work persisted to be carried on is not work
/// dropped (invariant 8), as a run carried on at once is not; a cancellation that writes no
/// intent is still refused.
fn promised_restart(settings: &[&Row], run: &str) -> bool {
    let Some(value) = settings
        .iter()
        .find(|setting| text(setting, "key") == Some("engine.forced-restarts"))
        .and_then(|setting| text(setting, "value"))
    else {
        return false;
    };
    let Ok(serde_json::Value::Array(intents)) = serde_json::from_str::<serde_json::Value>(value)
    else {
        return false;
    };
    intents.iter().any(|intent| {
        intent
            .get("cancelledRunId")
            .and_then(serde_json::Value::as_str)
            == Some(run)
    })
}

fn invariant_9(observation: &Observation, tables: &Tables, said: &mut impl FnMut(u8, String)) {
    let waiting: BTreeSet<&str> = rows(tables, "runs")
        .into_iter()
        .filter(|run| text(run, "status") == Some("awaiting_input"))
        .filter_map(|run| text(run, "id"))
        .collect();
    for process in &observation.processes {
        if let Some(run) = &process.run
            && process.alive
            && waiting.contains(run.as_str())
        {
            said(
                9,
                format!(
                    "{} is still alive while its run {run} awaits input",
                    process.name
                ),
            );
        }
    }
}

fn invariant_10(tables: &Tables, said: &mut impl FnMut(u8, String)) {
    let system: BTreeSet<&str> = rows(tables, "agents")
        .into_iter()
        .filter(|agent| text(agent, "role") == Some("system"))
        .filter_map(|agent| text(agent, "id"))
        .collect();
    let active: Vec<&str> = rows(tables, "runs")
        .into_iter()
        .filter(|run| {
            text(run, "status") == Some("running")
                && !text(run, "agent_id").is_some_and(|agent| system.contains(agent))
        })
        .filter_map(|run| text(run, "id"))
        .collect();
    if active.len() > CONCURRENCY {
        said(
            10,
            format!(
                "{} runs are running at once: {}",
                active.len(),
                active.join(", ")
            ),
        );
    }
}
