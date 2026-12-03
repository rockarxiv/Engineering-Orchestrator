//! `trialsRepo.ts`'s reads (a trial pipeline, its plan and step sources, the items of loops still
//! running) and `trialLoopsRepo.ts` whole: the rounds, outcomes and stops of the test-fix loop
//! (EO-587), and what a trial has spent.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::store::sql::{all, bind, boolean, bound, first, js, json_column};
use crate::core::store::{Outcome, Store};
use crate::ported::js::math_round;

use super::items::ids;
use super::{arg, nothing, or_undefined, text};

pub(super) fn answer(store: &Store, function: &str, args: &[Value]) -> Option<Outcome<Value>> {
    Some(match function {
        "getTrialPipeline" => store.read(|c| get_trial_pipeline(c, text(args, 0)).map(or_undefined)),
        "readTrialPlan" => store.read(|c| read_trial_plan(c, text(args, 0)).map(or_undefined)),
        "readTrialStepSources" => store.read(|c| read_trial_step_sources(c, text(args, 0))),
        "trialItemsInRunningLoops" => store.read(|c| {
            ids(
                c,
                "select i.id as id from \"items\" i
    join \"pipelines\" p on p.id = i.pipeline_id
    join \"items\" c on c.id = p.trial_conversation_id
    where i.trial_at is not null
      and i.archived_at is null
      and p.trial_at is not null
      and c.archived_at is null",
                &[],
            )
            .map(|ids| json!({ "$set": ids }))
        }),
        "recordTrialRound" => record_trial_round(store, arg(args, 0)),
        "listTrialRounds" => store.read(|c| {
            rounds(
                c,
                "WHERE trial_rounds.trial_pipeline_id = ?1 ORDER BY trial_rounds.number ASC",
                text(args, 0),
            )
            .map(Value::Array)
        }),
        "newestTrialRound" => store.read(|c| newest_trial_round(c, text(args, 0)).map(or_undefined)),
        "recordTrialOutcome" => record_trial_outcome(store, arg(args, 0)),
        "listTrialOutcomes" => store.read(|c| {
            Ok(Value::Array(
                all(
                    c,
                    &format!(
                        "SELECT {OUTCOME_COLUMNS} FROM trial_outcomes WHERE trial_outcomes.trial_pipeline_id = ?1 \
                         ORDER BY trial_outcomes.created_at ASC, trial_outcomes.id ASC"
                    ),
                    &[bound(text(args, 0))],
                )?
                .iter()
                .map(|row| outcome_of(row))
                .collect(),
            ))
        }),
        "trialOutcomeForRun" => store.read(|c| {
            Ok(Value::Bool(
                first(
                    c,
                    "SELECT id FROM trial_outcomes WHERE (trial_outcomes.item_id = ?1 AND trial_outcomes.run_id = ?2)",
                    &[bound(text(args, 0)), bound(text(args, 1))],
                )?
                .is_some(),
            ))
        }),
        "recordTrialStop" => record_trial_stop(store, arg(args, 0)),
        "trialStopByComment" => store.read(|c| {
            stops(c, "WHERE trial_stops.comment_id = ?1", text(args, 0))
                .map(|stops| or_undefined(stops.into_iter().next()))
        }),
        "listTrialStops" => store.read(|c| {
            stops(
                c,
                "WHERE trial_stops.trial_pipeline_id = ?1 ORDER BY trial_stops.created_at ASC, trial_stops.id ASC",
                text(args, 0),
            )
            .map(Value::Array)
        }),
        "openTrialStop" => store.read(|c| {
            stops(
                c,
                "WHERE (trial_stops.trial_pipeline_id = ?1 AND trial_stops.answered_at IS NULL) \
                 ORDER BY trial_stops.created_at DESC, trial_stops.id DESC LIMIT 1",
                text(args, 0),
            )
            .map(|stops| or_undefined(stops.into_iter().next()))
        }),
        "answerTrialStops" => nothing(answer_trial_stops(
            store,
            text(args, 0),
            arg(args, 1),
            args.get(2),
        )),
        "trialKeptGoing" => store.read(|c| trial_kept_going(c, text(args, 0))),
        "trialSpendCentsSince" => {
            store.read(|c| trial_spend_cents_since(c, text(args, 0), arg(args, 1)))
        }
        _ => return None,
    })
}

/// `getTrialPipeline(db, pipelineId)`: a trial's own columns, or `None` for a pipeline that is
/// not one.
pub fn get_trial_pipeline(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        "SELECT id, trial_at, trial_conversation_id, trial_target_pipeline_id FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    else {
        return Ok(None);
    };
    if matches!(row[1], Sql::Null) || matches!(row[2], Sql::Null) {
        return Ok(None);
    }
    Ok(Some(json!({
        "id": js(&row[0]),
        "trialAt": js(&row[1]),
        "conversationId": js(&row[2]),
        "targetPipelineId": js(&row[3]),
    })))
}

/// A non-empty string, as `z.string().min(1)` takes one.
fn filled(value: Option<&Value>) -> Option<Value> {
    match value {
        Some(Value::String(text)) if !text.is_empty() => Some(Value::String(text.clone())),
        _ => None,
    }
}

/// `TrialPlanSchema.safeParse(value)`.
fn trial_plan_of(value: &Value) -> Option<Value> {
    let plan = value.as_object()?;
    let list = |key: &str| match plan.get(key) {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => Some(items.clone()),
        Some(_) => None,
    };
    let mut steps = Vec::new();
    for step in list("steps")? {
        let step = step.as_object()?;
        let mode = match step.get("mode") {
            Some(Value::String(mode))
                if ["real", "redirected", "mocked"].contains(&mode.as_str()) =>
            {
                mode.clone()
            }
            _ => return None,
        };
        let mocks = match step.get("mocks") {
            None => Vec::new(),
            Some(Value::Array(mocks)) => mocks.clone(),
            Some(_) => return None,
        };
        let mut parsed = Vec::new();
        for mock in mocks {
            let mock = mock.as_object()?;
            let output = match mock.get("output") {
                Some(Value::String(output)) => output.clone(),
                _ => return None,
            };
            parsed.push(json!({
                "itemId": filled(mock.get("itemId"))?,
                "resultKey": filled(mock.get("resultKey"))?,
                "output": output,
            }));
        }
        steps.push(json!({ "stepId": filled(step.get("stepId"))?, "mode": mode, "mocks": parsed }));
    }
    let mut expected = Vec::new();
    for outcome in list("expected")? {
        let outcome = outcome.as_object()?;
        let criteria = match outcome.get("criteria") {
            None | Some(Value::Null) => Value::Null,
            Some(Value::String(criteria)) => Value::String(criteria.clone()),
            Some(_) => return None,
        };
        expected.push(json!({
            "itemId": filled(outcome.get("itemId"))?,
            "stepId": filled(outcome.get("stepId"))?,
            "criteria": criteria,
        }));
    }
    Some(json!({ "steps": steps, "expected": expected }))
}

/// `readTrialPlan(db, pipelineId)`: the trial's plan, an unreadable one as the empty plan; `None`
/// for a pipeline that is not a trial.
pub fn read_trial_plan(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        "SELECT trial_at, trial_plan FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    else {
        return Ok(None);
    };
    if matches!(row[0], Sql::Null) {
        return Ok(None);
    }
    let empty = json!({ "steps": [], "expected": [] });
    let stored = json_column(&row[1], "pipelines.trial_plan")?;
    let stored = if stored.is_null() {
        empty.clone()
    } else {
        stored
    };
    Ok(Some(trial_plan_of(&stored).unwrap_or(empty)))
}

/// `readTrialStepSources(db, pipelineId)`: each trial step's source step, `{}` for a pipeline that
/// is not a trial or a value `TrialStepSourcesSchema` refuses.
pub fn read_trial_step_sources(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Value> {
    let Some(row) = first(
        connection,
        "SELECT trial_at, trial_step_sources FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    else {
        return Ok(json!({}));
    };
    if matches!(row[0], Sql::Null) {
        return Ok(json!({}));
    }
    let stored = json_column(&row[1], "pipelines.trial_step_sources")?;
    Ok(match stored {
        Value::Null => json!({}),
        Value::Object(sources) if sources.values().all(Value::is_string) => Value::Object(sources),
        _ => json!({}),
    })
}

fn round_of(row: &[Sql]) -> Value {
    json!({
        "id": js(&row[0]),
        "trialPipelineId": js(&row[1]),
        "number": js(&row[2]),
        "startedAt": js(&row[3]),
        "startedBy": js(&row[4]),
    })
}

fn rounds(connection: &Connection, tail: &str, pipeline_id: &str) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        &format!(
            "SELECT id, trial_pipeline_id, number, started_at, started_by FROM trial_rounds {tail}"
        ),
        &[bound(pipeline_id)],
    )?
    .iter()
    .map(|row| round_of(row))
    .collect())
}

/// `newestTrialRound(db, trialPipelineId)`.
pub fn newest_trial_round(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Option<Value>> {
    Ok(rounds(
        connection,
        "WHERE trial_rounds.trial_pipeline_id = ?1 ORDER BY trial_rounds.number DESC LIMIT 1",
        pipeline_id,
    )?
    .into_iter()
    .next())
}

/// A field of an input object, `null` where it is absent.
fn field(input: &Value, key: &str) -> Value {
    input.get(key).cloned().unwrap_or(Value::Null)
}

/// `at ?? Date.now()`.
fn at_or_now(store: &Store, input: &Value, key: &str) -> Value {
    match input.get(key) {
        None | Some(Value::Null) => json!(store.now()),
        Some(at) => at.clone(),
    }
}

/// `recordTrialRound(db, { trialPipelineId, startedBy, at? })`: the next round, numbered on from
/// the newest.
pub fn record_trial_round(store: &Store, input: &Value) -> Outcome<Value> {
    let pipeline_id = input["trialPipelineId"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let newest = store.read(|c| newest_trial_round(c, &pipeline_id))?;
    let number = newest
        .and_then(|round| round["number"].as_f64())
        .unwrap_or(0.0)
        + 1.0;
    let round = json!({
        "id": store.new_id(),
        "trialPipelineId": pipeline_id,
        "number": crate::ported::js::number(number),
        "startedAt": at_or_now(store, input, "at"),
        "startedBy": field(input, "startedBy"),
    });
    store.write(|c| {
        c.execute(
            "INSERT INTO trial_rounds (id, trial_pipeline_id, number, started_at, started_by) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params_from_iter(
                ["id", "trialPipelineId", "number", "startedAt", "startedBy"]
                    .iter()
                    .map(|key| bind(&round[*key])),
            ),
        )?;
        Ok(())
    })?;
    Ok(round)
}

const OUTCOME_COLUMNS: &str = "id, trial_pipeline_id, round_id, item_id, event, step_id, result, failed, run_id, comment_id, created_at";

fn outcome_of(row: &[Sql]) -> Value {
    json!({
        "id": js(&row[0]),
        "trialPipelineId": js(&row[1]),
        "roundId": js(&row[2]),
        "itemId": js(&row[3]),
        "event": js(&row[4]),
        "stepId": js(&row[5]),
        "result": js(&row[6]),
        "failed": boolean(&row[7]),
        "runId": js(&row[8]),
        "commentId": js(&row[9]),
        "createdAt": js(&row[10]),
    })
}

/// `recordTrialOutcome(db, input)`: the outcome as written, its id minted and its time now unless
/// given — the input's own fields first, in its order, as `{ ...input, id, createdAt }` spreads.
pub fn record_trial_outcome(store: &Store, input: &Value) -> Outcome<Value> {
    let mut outcome: Map<String, Value> = input.as_object().cloned().unwrap_or_default();
    let created_at = at_or_now(store, input, "createdAt");
    outcome.insert("id".into(), json!(store.new_id()));
    outcome.insert("createdAt".into(), created_at);
    let outcome = Value::Object(outcome);
    store.write(|c| {
        c.execute(
            &format!("INSERT INTO trial_outcomes ({OUTCOME_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"),
            rusqlite::params_from_iter(
                [
                    "id",
                    "trialPipelineId",
                    "roundId",
                    "itemId",
                    "event",
                    "stepId",
                    "result",
                    "failed",
                    "runId",
                    "commentId",
                    "createdAt",
                ]
                .iter()
                .map(|key| bind(&field(&outcome, key))),
            ),
        )?;
        Ok(())
    })?;
    Ok(outcome)
}

const STOP_COLUMNS: &str = "id, trial_pipeline_id, guard, comment_id, created_at, choice, answered_at, answered_after_round";

fn stop_of(row: &[Sql]) -> Value {
    json!({
        "id": js(&row[0]),
        "trialPipelineId": js(&row[1]),
        "guard": js(&row[2]),
        "commentId": js(&row[3]),
        "createdAt": js(&row[4]),
        "choice": js(&row[5]),
        "answeredAt": js(&row[6]),
        "answeredAfterRound": js(&row[7]),
    })
}

fn stops(connection: &Connection, tail: &str, key: &str) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        &format!("SELECT {STOP_COLUMNS} FROM trial_stops {tail}"),
        &[bound(key)],
    )?
    .iter()
    .map(|row| stop_of(row))
    .collect())
}

/// `recordTrialStop(db, { trialPipelineId, guard, commentId, at? })`: an unanswered stop.
pub fn record_trial_stop(store: &Store, input: &Value) -> Outcome<Value> {
    let stop = json!({
        "id": store.new_id(),
        "trialPipelineId": field(input, "trialPipelineId"),
        "guard": field(input, "guard"),
        "commentId": field(input, "commentId"),
        "createdAt": at_or_now(store, input, "at"),
        "choice": null,
        "answeredAt": null,
        "answeredAfterRound": null,
    });
    store.write(|c| {
        c.execute(
            &format!("INSERT INTO trial_stops ({STOP_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL)"),
            rusqlite::params_from_iter(
                ["id", "trialPipelineId", "guard", "commentId", "createdAt"]
                    .iter()
                    .map(|key| bind(&stop[*key])),
            ),
        )?;
        Ok(())
    })?;
    Ok(stop)
}

/// `answerTrialStops(db, trialPipelineId, choice, at = Date.now())`: every open stop answered,
/// after the newest round.
pub fn answer_trial_stops(
    store: &Store,
    pipeline_id: &str,
    choice: &Value,
    at: Option<&Value>,
) -> Outcome<()> {
    let at = match at {
        Some(at) if !at.is_null() && !crate::core::unported::is_undefined(at) => bind(at),
        _ => Sql::Integer(store.now()),
    };
    let after = store
        .read(|c| newest_trial_round(c, pipeline_id))?
        .map_or(Sql::Integer(0), |round| bind(&round["number"]));
    store.write(|c| {
        c.execute(
            "UPDATE trial_stops SET choice = ?1, answered_at = ?2, answered_after_round = ?3 \
             WHERE (trial_stops.trial_pipeline_id = ?4 AND trial_stops.answered_at IS NULL)",
            rusqlite::params![bind(choice), at, after, pipeline_id],
        )?;
        Ok(())
    })
}

/// `trialKeptGoing(db, trialPipelineId)`: the last round and time a person said to keep going.
pub fn trial_kept_going(connection: &Connection, pipeline_id: &str) -> rusqlite::Result<Value> {
    let row = first(
        connection,
        "SELECT max(trial_stops.answered_after_round), max(trial_stops.answered_at) FROM trial_stops \
         WHERE (trial_stops.trial_pipeline_id = ?1 AND trial_stops.choice = 'Keep going' AND trial_stops.answered_at IS NOT NULL)",
        &[bound(pipeline_id)],
    )?;
    let or_zero = |value: Option<&Sql>| match value {
        None | Some(Sql::Null) => json!(0),
        Some(value) => js(value),
    };
    Ok(json!({
        "afterRound": or_zero(row.as_ref().map(|row| &row[0])),
        "at": or_zero(row.as_ref().map(|row| &row[1])),
    }))
}

/// A summed column as a number, `0` for none.
fn total(row: Option<Vec<Sql>>) -> f64 {
    match row.as_ref().map(|row| &row[0]) {
        Some(Sql::Integer(total)) => *total as f64,
        Some(Sql::Real(total)) => *total,
        _ => 0.0,
    }
}

/// `trialSpendCentsSince(db, trialPipelineId, since)`: the runs' and side calls' spend on a
/// trial's items since a time, in cents.
pub fn trial_spend_cents_since(
    connection: &Connection,
    pipeline_id: &str,
    since: &Value,
) -> rusqlite::Result<Value> {
    let runs = total(first(
        connection,
        "select sum(\"runs\".\"cost_cents\") as total from \"runs\" join \"items\" on \"items\".\"id\" = \"runs\".\"item_id\" \
         where \"items\".\"pipeline_id\" = ?1 and \"runs\".\"started_at\" >= ?2",
        &[bound(pipeline_id), bind(since)],
    )?);
    let side = total(first(
        connection,
        "SELECT sum(side_calls.cost_microcents) FROM side_calls INNER JOIN items ON items.id = side_calls.item_id \
         WHERE (items.pipeline_id = ?1 AND side_calls.started_at >= ?2)",
        &[bound(pipeline_id), bind(since)],
    )?);
    Ok(crate::ported::js::number(
        runs + math_round(side / 1_000_000.0),
    ))
}
