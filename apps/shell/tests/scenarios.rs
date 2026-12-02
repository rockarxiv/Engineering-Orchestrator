//! The scenario harness's recordings, read in Rust (rust/CORE.md §3).
//!
//! `tests/scenarios/<name>.json` is a scenario compiled from
//! `apps/desktop/src/main/testing/scenarios/<name>.scenario.ts` (`node scripts/scenarios.mjs`),
//! and `<name>.expected.json` is the timeline the TypeScript backend recorded for it
//! (`EO_UPDATE_SCENARIOS=1 npx vitest run src/main/testing/scenarios.test.ts` in apps/desktop,
//! which also fails whenever the TypeScript no longer does what it recorded).
//!
//! Here every scenario and every timeline must parse into the Rust model of the format
//! (`scenarios/model.rs`), belong together step for step, and be accepted by the oracles
//! re-implemented in Rust (`scenarios/oracles.rs`). When the Rust core exists, the runner that
//! drives it records a timeline of the same shape, and these are the checks it plugs into.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;

#[path = "scenarios/model.rs"]
mod model;
#[path = "scenarios/oracles.rs"]
mod oracles;

use model::{Cell, Change, Row, Scenario, Step, Timeline};

fn directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenarios")
}

fn read<T: DeserializeOwned>(path: &Path) -> T {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Every scenario's name: the stems of `<name>.json` beside their `.expected.json`.
fn names() -> BTreeSet<String> {
    let mut scenarios = BTreeSet::new();
    let mut timelines = BTreeSet::new();
    for entry in std::fs::read_dir(directory()).expect("tests/scenarios") {
        let name = entry
            .expect("an entry")
            .file_name()
            .to_string_lossy()
            .into_owned();
        if let Some(stem) = name.strip_suffix(".expected.json") {
            timelines.insert(stem.to_owned());
        } else if let Some(stem) = name.strip_suffix(".json") {
            scenarios.insert(stem.to_owned());
        }
    }
    assert_eq!(
        scenarios, timelines,
        "every scenario needs its recorded timeline, and every timeline its scenario"
    );
    scenarios
}

fn load(name: &str) -> (Scenario, Timeline) {
    (
        read(&directory().join(format!("{name}.json"))),
        read(&directory().join(format!("{name}.expected.json"))),
    )
}

#[test]
fn there_are_scenarios_to_check() {
    assert!(
        names().len() >= 6,
        "the harness's first gate asks for at least six"
    );
}

#[test]
fn every_scenario_and_timeline_parses_and_belongs_together() {
    for name in names() {
        let (scenario, timeline) = load(&name);
        assert_eq!(scenario.name, name, "{name}.json names itself");
        assert_eq!(
            timeline.scenario, name,
            "{name}.expected.json names its scenario"
        );
        assert!(
            !scenario.lifted_from.is_empty(),
            "{name} says which suites it is lifted from"
        );
        assert!(
            matches!(scenario.steps.first(), Some(Step::Start { .. })),
            "{name} starts the backend first"
        );
        assert_eq!(
            timeline.observations.len(),
            scenario.steps.len(),
            "{name}: one observation per step"
        );
        let mut at = 0;
        for (index, observation) in timeline.observations.iter().enumerate() {
            assert_eq!(
                observation.step, index,
                "{name}: observations in step order"
            );
            assert!(
                observation.at >= at,
                "{name}, step {index}: virtual time never goes back"
            );
            at = observation.at;
            for table in observation.tables.keys() {
                assert!(
                    timeline.keys.contains_key(table),
                    "{name}, step {index}: {table} is observed without a key"
                );
            }
            let answered = observation.answer.is_some();
            let invoked = matches!(
                scenario.steps[index],
                Step::Invoke { .. }
                    | Step::Mcp { .. }
                    | Step::CloseRequested { .. }
                    | Step::RecordServer { .. }
            );
            assert!(
                answered <= invoked,
                "{name}, step {index}: only an invoke, an MCP request, a close request or the record server is answered"
            );
        }
        // A release names a fake CLI the timeline has seen start by then.
        for (index, step) in scenario.steps.iter().enumerate() {
            if let Step::Release { cli, n } = step {
                assert!(*n > 0, "{name}, step {index}: releases at least one line");
                let seen = timeline.observations[..index].iter().any(|observation| {
                    observation
                        .processes
                        .iter()
                        .any(|process| &process.name == cli)
                });
                assert!(seen, "{name}, step {index}: {cli} had not started");
            }
        }
    }
}

/// A scenario serving a fake Jira observes what it received after every step, and nothing else
/// does; every request it received was answered by a route it names or by its 404.
#[test]
fn only_a_scenario_with_a_fake_jira_records_requests() {
    for name in names() {
        let (scenario, timeline) = load(&name);
        for observation in &timeline.observations {
            assert_eq!(
                observation.requests.is_some(),
                scenario.jira.is_some(),
                "{name}: step {} records requests only with a fake Jira",
                observation.step
            );
        }
        if let Some(jira) = &scenario.jira {
            assert!(
                !jira.routes.is_empty(),
                "{name}: a fake Jira with no routes"
            );
            assert!(
                timeline.keys.contains_key("outbox"),
                "{name}: a scenario with a fake Jira observes the outbox"
            );
        }
    }
}

/// The steps W7's harness added (rust/W7D.md, H1) parse as format.ts writes them, before any
/// scenario uses them.
#[test]
fn the_close_and_record_server_steps_parse() {
    let steps: Vec<Step> = serde_json::from_value(serde_json::json!([
        { "do": "closeRequested", "kind": "quit", "answer": "cancel-and-close" },
        { "do": "closeRequested", "kind": "window", "answer": "keep-open" },
        { "do": "recordServer", "action": "start", "seed": [{ "table": "people", "rows": [{ "id": "p" }] }], "sql": [], "settings": { "a": 1 } },
        { "do": "recordServer", "action": "invoke", "channel": "people:list", "payload": {} },
        { "do": "recordServer", "action": "stop" },
    ]))
    .expect("the new steps parse");
    assert!(matches!(
        steps[0],
        Step::CloseRequested {
            kind: model::CloseKind::Quit,
            answer: model::QuitChoice::CancelAndClose
        }
    ));
    assert!(matches!(
        steps[1],
        Step::CloseRequested {
            kind: model::CloseKind::Window,
            answer: model::QuitChoice::KeepOpen
        }
    ));
    assert!(matches!(
        &steps[3],
        Step::RecordServer { action: model::RecordServerAction::Invoke, channel: Some(channel), .. } if channel == "people:list"
    ));
    assert!(
        serde_json::from_value::<Step>(
            serde_json::json!({ "do": "closeRequested", "kind": "quit", "answer": "maybe" })
        )
        .is_err()
    );
}

#[test]
fn the_oracles_accept_every_recorded_timeline() {
    for name in names() {
        let (_, timeline) = load(&name);
        let failures = oracles::check_timeline(&timeline);
        assert!(failures.is_empty(), "{name}:\n{}", failures.join("\n"));
    }
}

// ─── The oracles are not tautologies: each refuses a timeline that breaks its invariant. ───

fn first_where(
    timeline: &Timeline,
    table: &str,
    wanted: impl Fn(&Change) -> bool,
) -> (usize, usize) {
    for (index, observation) in timeline.observations.iter().enumerate() {
        if let Some(delta) = observation.tables.get(table)
            && let Some(position) = delta.changed.iter().position(&wanted)
        {
            return (index, position);
        }
    }
    panic!("no change in {table} to break")
}

fn complaints(timeline: &Timeline, invariant: u8) -> usize {
    let marker = format!(": invariant {invariant}: ");
    oracles::check_timeline(timeline)
        .iter()
        .filter(|failure| failure.contains(&marker))
        .count()
}

fn text_cell(row: &mut Row, column: &str, value: &str) {
    row.insert(column.to_owned(), Some(Cell::Text(value.to_owned())));
}

#[test]
fn invariant_1_refuses_a_move_without_a_transition() {
    let (_, mut timeline) = load("claude-run-to-completion");
    let (index, _) = first_where(&timeline, "items", |change| {
        model::text(&change.before, "step_id") != model::text(&change.after, "step_id")
    });
    timeline.observations[index]
        .tables
        .get_mut("transitions")
        .expect("transitions")
        .added
        .clear();
    assert!(complaints(&timeline, 1) > 0);
}

#[test]
fn invariant_3_refuses_a_changed_or_removed_run_event() {
    let (_, mut timeline) = load("claude-run-to-completion");
    let (index, row) = timeline
        .observations
        .iter()
        .enumerate()
        .find_map(|(index, observation)| {
            observation
                .tables
                .get("run_events")?
                .added
                .first()
                .map(|row| (index, row.clone()))
        })
        .expect("a run event");
    let mut after = row.clone();
    text_cell(&mut after, "payload", "{}");
    let later = &mut timeline.observations[index + 1];
    later
        .tables
        .get_mut("run_events")
        .expect("run_events")
        .changed
        .push(Change {
            before: row.clone(),
            after,
        });
    assert!(complaints(&timeline, 3) > 0, "a changed row");

    let (_, mut timeline) = load("claude-run-to-completion");
    timeline.observations[index + 1]
        .tables
        .get_mut("run_events")
        .expect("run_events")
        .removed
        .push(row);
    assert!(
        complaints(&timeline, 3) > 0,
        "a removed row of an item that remains"
    );
}

#[test]
fn invariant_8_refuses_a_failed_run_nobody_was_told_about() {
    let (_, mut timeline) = load("cli-crash-mid-run");
    let (index, _) = first_where(&timeline, "runs", |change| {
        model::text(&change.after, "status") == Some("failed")
    });
    for observation in &mut timeline.observations[..=index] {
        if let Some(comments) = observation.tables.get_mut("comments") {
            comments.added.clear();
        }
    }
    for observation in &mut timeline.observations[index + 1..] {
        if let Some(runs) = observation.tables.get_mut("runs") {
            runs.added.clear();
        }
    }
    assert!(complaints(&timeline, 8) > 0);
}

/// "Stop agents and close" ends the run with no comment: what carries the work on is the forced
/// restart persisted beside the pause. Without it the run was dropped.
#[test]
fn invariant_8_refuses_a_run_stopped_to_be_carried_on_when_nothing_persisted_it() {
    let (_, mut timeline) = load("quit-cancel-and-close");
    assert_eq!(complaints(&timeline, 8), 0, "as recorded");
    let (index, _) = first_where(&timeline, "runs", |change| {
        model::text(&change.after, "status") == Some("cancelled")
    });
    timeline.observations[index]
        .tables
        .get_mut("app_settings")
        .expect("app_settings")
        .added
        .retain(|row| model::text(row, "key") != Some("engine.forced-restarts"));
    assert!(complaints(&timeline, 8) > 0);
}

#[test]
fn invariant_9_refuses_a_process_left_alive_after_an_escalation() {
    let (_, mut timeline) = load("escalation-ends-run");
    let (index, position) = first_where(&timeline, "runs", |change| {
        model::text(&change.after, "status") == Some("awaiting_input")
    });
    let run = model::text(
        &timeline.observations[index].tables["runs"].changed[position].after,
        "id",
    )
    .expect("an id")
    .to_owned();
    let process = timeline.observations[index]
        .processes
        .iter_mut()
        .find(|process| process.run.as_deref() == Some(run.as_str()))
        .expect("the run's process");
    process.alive = true;
    assert!(complaints(&timeline, 9) > 0);
}

#[test]
fn invariant_10_refuses_two_runs_at_once() {
    let (_, mut timeline) = load("concurrency-one-holds-second-item");
    let (index, row) = timeline
        .observations
        .iter()
        .enumerate()
        .find_map(|(index, observation)| {
            observation
                .tables
                .get("runs")?
                .added
                .iter()
                .find(|run| model::text(run, "status") == Some("running"))
                .map(|row| (index, row.clone()))
        })
        .expect("a running run");
    let mut second = row;
    text_cell(&mut second, "id", "<a second run>");
    timeline.observations[index]
        .tables
        .get_mut("runs")
        .expect("runs")
        .added
        .push(second);
    assert!(complaints(&timeline, 10) > 0);
}
