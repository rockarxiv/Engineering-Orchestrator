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
pub(crate) fn trial_plan_of(value: &Value) -> Option<Value> {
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

// ── What making a trial writes (W8 C8b) ─────────────────────────────

/// A write on a pipeline that is not a trial: `trialsRepo.ts` throws one, naming the pipeline.
fn not_a_trial(connection: &Connection, pipeline_id: &str, what: &str) -> rusqlite::Result<()> {
    if get_trial_pipeline(connection, pipeline_id)?.is_some() {
        return Ok(());
    }
    Err(crate::core::store::refuse(format!(
        "Pipeline {pipeline_id} is not a trial, and only a trial {what}."
    )))
}

/// `markTrialPipeline(db, pipelineId, { conversationId, targetPipelineId, at })`.
pub fn mark_trial_pipeline(
    connection: &Connection,
    pipeline_id: &str,
    conversation_id: &Value,
    target_pipeline_id: &Value,
    at: i64,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE pipelines SET trial_at = ?2, trial_conversation_id = ?3, trial_target_pipeline_id = ?4 WHERE pipelines.id = ?1",
        rusqlite::params![pipeline_id, at, bind(conversation_id), bind(target_pipeline_id)],
    )?;
    Ok(())
}

/// `writeTrialPlan(db, pipelineId, plan)`: the plan, and `updated_at` with it.
pub fn write_trial_plan(
    connection: &Connection,
    pipeline_id: &str,
    plan: &Value,
    now: i64,
) -> rusqlite::Result<()> {
    not_a_trial(connection, pipeline_id, "has a plan")?;
    connection.execute(
        "UPDATE pipelines SET trial_plan = ?2, updated_at = ?3 WHERE pipelines.id = ?1",
        rusqlite::params![pipeline_id, crate::core::store::sql::json_text(plan), now],
    )?;
    Ok(())
}

/// `writeTrialStepSources(db, pipelineId, sources)`.
pub fn write_trial_step_sources(
    connection: &Connection,
    pipeline_id: &str,
    sources: &Value,
) -> rusqlite::Result<()> {
    not_a_trial(connection, pipeline_id, "'s steps are copies")?;
    connection.execute(
        "UPDATE pipelines SET trial_step_sources = ?2 WHERE pipelines.id = ?1",
        rusqlite::params![pipeline_id, crate::core::store::sql::json_text(sources)],
    )?;
    Ok(())
}

/// `writeTrialActions(db, pipelineId, actions)`: none as `null`, and `updated_at` with them.
pub fn write_trial_actions(
    connection: &Connection,
    pipeline_id: &str,
    actions: &[Value],
    now: i64,
) -> rusqlite::Result<()> {
    not_a_trial(connection, pipeline_id, "carries definitions of its own")?;
    let stored = if actions.is_empty() {
        Sql::Null
    } else {
        crate::core::store::sql::json_text(&Value::Array(actions.to_vec()))
    };
    connection.execute(
        "UPDATE pipelines SET trial_actions = ?2, updated_at = ?3 WHERE pipelines.id = ?1",
        rusqlite::params![pipeline_id, stored, now],
    )?;
    Ok(())
}

/// `readTrialActions(db, pipelineId)`: as stored, none for a pipeline that is not a trial.
pub fn read_trial_actions(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    let Some(row) = first(
        connection,
        "SELECT trial_at, trial_actions FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    else {
        return Ok(Vec::new());
    };
    if matches!(row[0], Sql::Null) {
        return Ok(Vec::new());
    }
    Ok(match json_column(&row[1], "pipelines.trial_actions")? {
        Value::Array(actions) => actions,
        _ => Vec::new(),
    })
}

/// `writeTrialDesign(db, pipelineId, design)`.
pub fn write_trial_design(
    connection: &Connection,
    pipeline_id: &str,
    design: &Value,
) -> rusqlite::Result<()> {
    not_a_trial(connection, pipeline_id, "has a design")?;
    connection.execute(
        "UPDATE pipelines SET trial_design = ?2 WHERE pipelines.id = ?1",
        rusqlite::params![pipeline_id, crate::core::store::sql::json_text(design)],
    )?;
    Ok(())
}

/// `readTrialDesign(db, pipelineId)`: the design as `TrialDesignSchema` reads it, or `None` for a
/// pipeline that is not a trial, a trial with none, and one that no longer parses.
pub fn read_trial_design(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        "SELECT trial_at, trial_design FROM pipelines WHERE pipelines.id = ?1",
        &[bound(pipeline_id)],
    )?
    else {
        return Ok(None);
    };
    if matches!(row[0], Sql::Null) {
        return Ok(None);
    }
    Ok(trial_design_of(&json_column(
        &row[1],
        "pipelines.trial_design",
    )?))
}

/// A record of strings, as `z.record(z.string(), z.string())` holds one.
fn strings_record(value: Option<&Value>) -> Option<Value> {
    match value {
        Some(Value::Object(record)) if record.values().all(Value::is_string) => {
            Some(Value::Object(record.clone()))
        }
        _ => None,
    }
}

/// `TrialDesignSchema.safeParse(value)`: the fields in the schema's order, each default filled.
/// The draft and plan are kept as written (the design was written from their parsed values), and
/// the approved graph's steps and routes held to the view schemas' keys and order.
fn trial_design_of(value: &Value) -> Option<Value> {
    let design = value.as_object()?;
    let comment_id = filled(design.get("commentId"))?;
    let draft = design
        .get("draft")
        .filter(|draft| draft.is_object())?
        .clone();
    let plan = design.get("plan").filter(|plan| plan.is_object())?.clone();
    let step_ids = strings_record(design.get("stepIds"))?;
    let module_ids = strings_record(design.get("moduleIds"))?;
    let defaulted = |key: &str, fallback: Value, check: fn(&Value) -> bool| match design.get(key) {
        None => Some(fallback),
        Some(value) if check(value) => Some(value.clone()),
        Some(_) => None,
    };
    let filed = defaulted("filed", json!({}), |value| {
        strings_record(Some(value)).is_some()
    })?;
    let rounds = defaulted("rounds", json!({}), |value| {
        value.as_object().is_some_and(|rounds| {
            rounds
                .values()
                .all(|round| round.as_f64().is_some_and(|n| n.fract() == 0.0))
        })
    })?;
    let applied = defaulted("applied", Value::Null, |value| {
        value.is_null() || value.is_string()
    })?;
    let module_code = defaulted("moduleCode", json!({}), |value| {
        strings_record(Some(value)).is_some()
    })?;
    let approved_graph = match design.get("approvedGraph") {
        None | Some(Value::Null) => Value::Null,
        Some(graph) => resolved_graph_of(graph)?,
    };
    let pending = match design.get("pending") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Object(pending)) => {
            let reasons = match pending.get("reasons") {
                Some(Value::Array(reasons)) if reasons.iter().all(Value::is_string) => {
                    reasons.clone()
                }
                _ => return None,
            };
            json!({ "commentId": filled(pending.get("commentId"))?, "reasons": reasons })
        }
        Some(_) => return None,
    };
    Some(json!({
        "commentId": comment_id,
        "draft": draft,
        "plan": plan,
        "stepIds": step_ids,
        "moduleIds": module_ids,
        "filed": filed,
        "rounds": rounds,
        "applied": applied,
        "moduleCode": module_code,
        "approvedGraph": approved_graph,
        "pending": pending,
    }))
}

/// `ResolvedGraphSchema.parse(value)`: each step as `PipelineStepViewSchema` holds it and each
/// route as `StepRouteViewSchema` does, keys in their order with their defaults.
pub fn resolved_graph_of(value: &Value) -> Option<Value> {
    let graph = value.as_object()?;
    let steps = graph.get("steps")?.as_array()?;
    let routes = graph.get("routes")?.as_array()?;
    let entry = match graph.get("entryStepId") {
        Some(Value::String(entry)) => Value::String(entry.clone()),
        Some(Value::Null) => Value::Null,
        _ => return None,
    };
    let step_views: Vec<Value> = steps.iter().map(step_view_of).collect::<Option<_>>()?;
    let route_views: Vec<Value> = routes.iter().map(route_view_of).collect::<Option<_>>()?;
    Some(json!({ "steps": step_views, "routes": route_views, "entryStepId": entry }))
}

/// One object's keys in `order`, each absent one given its default (`None`: required).
fn in_order(fields: &Map<String, Value>, order: &[(&str, Option<Value>)]) -> Option<Value> {
    let mut held = Map::new();
    for (key, default) in order {
        match (fields.get(*key), default) {
            (Some(value), _) => {
                held.insert((*key).to_owned(), value.clone());
            }
            (None, Some(default)) => {
                held.insert((*key).to_owned(), default.clone());
            }
            (None, None) => return None,
        }
    }
    Some(Value::Object(held))
}

fn step_view_of(step: &Value) -> Option<Value> {
    let fields = step.as_object()?;
    let mut view = in_order(
        fields,
        &[
            ("id", None),
            ("pipelineId", None),
            ("position", None),
            ("name", None),
            ("type", None),
            ("agentId", Some(Value::Null)),
            ("entryAction", None),
            ("instructionsSummary", None),
            ("isTerminal", None),
            ("planMode", None),
            ("workspaceMode", Some(json!("isolated"))),
            ("workspaceId", Some(Value::Null)),
            ("inputs", Some(json!({}))),
            ("timeoutMs", Some(Value::Null)),
            ("watch", Some(Value::Null)),
            ("results", Some(json!([]))),
            ("moduleVersion", Some(Value::Null)),
            ("brief", Some(Value::Null)),
        ],
    )?;
    if let Some(Value::Object(watch)) = view.get("watch").cloned() {
        let mut settled = Map::new();
        if let Some(every) = watch.get("everyMinutes") {
            settled.insert("everyMinutes".into(), every.clone());
        }
        if let Some(give_up) = watch.get("giveUpAfterHours") {
            settled.insert("giveUpAfterHours".into(), give_up.clone());
        }
        if let Some(never) = watch.get("neverGivesUp") {
            settled.insert("neverGivesUp".into(), never.clone());
        }
        view["watch"] = Value::Object(settled);
    }
    if let Some(Value::Array(results)) = view.get("results").cloned() {
        let held: Vec<Value> = results
            .iter()
            .map(|result| {
                in_order(
                    result.as_object()?,
                    &[
                        ("key", None),
                        ("label", None),
                        ("tone", Some(json!("info"))),
                        ("requiresComment", Some(Value::Bool(false))),
                    ],
                )
            })
            .collect::<Option<_>>()?;
        view["results"] = Value::Array(held);
    }
    Some(view)
}

fn route_view_of(route: &Value) -> Option<Value> {
    in_order(
        route.as_object()?,
        &[
            ("id", None),
            ("pipelineId", None),
            ("fromStepId", None),
            ("resultKey", None),
            ("label", None),
            ("tone", None),
            ("target", None),
            ("position", None),
            ("traversalLimit", Some(Value::Null)),
        ],
    )
}

/// `listTrialPipelinesForConversation(db, conversationId)`: oldest first.
pub fn list_trial_pipelines_for_conversation(
    connection: &Connection,
    conversation_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    Ok(all(
        connection,
        "SELECT id, trial_at, trial_conversation_id, trial_target_pipeline_id FROM pipelines \
         WHERE (pipelines.trial_at IS NOT NULL AND pipelines.trial_conversation_id = ?1) \
         ORDER BY pipelines.trial_at, pipelines.id",
        &[bound(conversation_id)],
    )?
    .iter()
    .filter(|row| !matches!(row[1], Sql::Null) && !matches!(row[2], Sql::Null))
    .map(|row| {
        json!({
            "id": js(&row[0]),
            "trialAt": js(&row[1]),
            "conversationId": js(&row[2]),
            "targetPipelineId": js(&row[3]),
        })
    })
    .collect())
}

/// `listTrialItemIds(db, pipelineId)`: archived or not.
pub fn list_trial_item_ids(
    connection: &Connection,
    pipeline_id: &str,
) -> rusqlite::Result<Vec<String>> {
    Ok(all(
        connection,
        "SELECT id FROM items WHERE (items.pipeline_id = ?1 AND items.trial_at IS NOT NULL)",
        &[bound(pipeline_id)],
    )?
    .iter()
    .filter_map(|row| crate::core::store::sql::text(&row[0]))
    .collect())
}

/// `latestTrialGrant(db, moduleId, trialPipelineId)`: `{ withdrawnAt }` of the newest, held or not.
pub fn latest_trial_grant(
    connection: &Connection,
    module_id: &str,
    trial_pipeline_id: &str,
) -> rusqlite::Result<Option<Value>> {
    Ok(first(
        connection,
        "SELECT id, withdrawn_at FROM module_trial_grants WHERE (module_trial_grants.module_id = ?1 \
         AND module_trial_grants.trial_pipeline_id = ?2) \
         ORDER BY module_trial_grants.granted_at DESC, module_trial_grants.id DESC LIMIT 1",
        &[bound(module_id), bound(trial_pipeline_id)],
    )?
    .map(|row| json!({ "id": js(&row[0]), "withdrawnAt": js(&row[1]) })))
}

/// `grantTrial(db, { moduleId, trialPipelineId, grantedBy, at })`: the grant held before for the
/// same module and trial withdrawn, and one covering what the manifest needs now written.
pub fn grant_trial(
    connection: &Connection,
    id: &str,
    module_id: &str,
    trial_pipeline_id: &str,
    granted_by: &str,
    at: i64,
) -> rusqlite::Result<()> {
    let Some(row) = first(
        connection,
        "SELECT manifest FROM modules WHERE modules.id = ?1",
        &[bound(module_id)],
    )?
    else {
        return Err(crate::core::store::refuse(format!(
            "No module {module_id} to grant."
        )));
    };
    let manifest = json_column(&row[0], "modules.manifest")?;
    let needs = &manifest["needs"];
    let listed = |key: &str| needs.get(key).cloned().unwrap_or_else(|| json!([]));
    let granted = json!({
        "bin": listed("bin"),
        "env": listed("env"),
        "network": needs.get("network").cloned().unwrap_or(Value::Bool(false)),
        "sideEffects": manifest.get("sideEffects") == Some(&Value::Bool(true)),
        "create": needs.get("create").cloned().unwrap_or(Value::Bool(false)),
    });
    connection.execute(
        "UPDATE module_trial_grants SET withdrawn_at = ?3 WHERE (module_trial_grants.module_id = ?1 \
         AND module_trial_grants.trial_pipeline_id = ?2 AND module_trial_grants.withdrawn_at IS NULL)",
        rusqlite::params![module_id, trial_pipeline_id, at],
    )?;
    connection.execute(
        "INSERT INTO module_trial_grants (id, module_id, trial_pipeline_id, granted_by, granted_at, needs, withdrawn_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
        rusqlite::params![
            id,
            module_id,
            trial_pipeline_id,
            granted_by,
            at,
            crate::core::store::sql::json_text(&granted)
        ],
    )?;
    Ok(())
}

/// `newestModuleVersion(db, moduleId)`: its newest version's number, approved or not.
pub fn newest_module_version(connection: &Connection, module_id: &str) -> rusqlite::Result<Value> {
    Ok(first(
        connection,
        "SELECT number FROM module_versions WHERE module_versions.module_id = ?1 ORDER BY module_versions.number DESC LIMIT 1",
        &[bound(module_id)],
    )?
    .map_or(Value::Null, |row| js(&row[0])))
}
