//! The assistant's cards for jobs (`roles/jobCards.ts`, EO-786, EO-856): making one, changing
//! one, deleting one, and a webhook job's two buttons — a new signing secret and a test event.
//!
//! The agent has no tool that writes a job: it names the change, and the person presses the
//! card. What the card shows is EO's read of the rows, in words — the job as it is and as pressing
//! the card would leave it — and never a webhook trigger's signing secret. A card about nothing
//! (a project, pipeline, job or watch module that is not here, a change that changes nothing) is
//! refused before it is posted, in a sentence the agent is handed back (invariant 8). Where a job
//! runs (`runsOnOf`, `jobs/placement.ts`) and whether a module can be a watch job's intake
//! (`unfitWatchModule`, [`crate::core::jobs::watch`]) are the job loops' own answers. Nothing here
//! writes.

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::core::store::sql::{all, bound, first, js, json_column};
use crate::core::store::{Outcome, Store, Thrown};

use super::discussion_proposals::js_entries;
use super::reads::get_item;
use super::{field, number, template, text, thrown};

/// `JOB_CARD_CLEAR`: what a change to a job writes for a limit it clears.
pub const JOB_CARD_CLEAR: &str = "none";

/// `DEFAULT_CATCH_UP_MINUTES`.
const DEFAULT_CATCH_UP_MINUTES: f64 = 180.0;

/// `DEFAULT_JOB_RUNS_ON` (`@eo/core`'s `placement.ts`).
const DEFAULT_JOB_RUNS_ON: &str = "device";

/// `isJobCard(card)`.
pub fn is_job_card(card: &Value) -> bool {
    matches!(
        text(card, "kind"),
        Some("jobCreate" | "jobUpdate" | "jobDelete" | "jobWebhook")
    )
}

const JOB_COLUMNS: &str = "id, project_id, name, trigger, pipeline_id, template, owner_id, paused_at, paused_reason, \
     budget_per_occurrence_cents, max_items_per_hour, runs_on, workspace_id, deleted_at, created_at, updated_at";

/// `toJob`: a row as `getJob` hands it back, its trigger and template parsed.
fn job_of(row: &[Sql]) -> rusqlite::Result<Value> {
    let trigger = crate::ported::jobs::parse_trigger(&json_column(&row[3], "jobs.trigger")?)
        .ok_or_else(|| {
            crate::core::store::refuse("ZodError: a job's trigger is not one EO reads")
        })?;
    let template = match json_column(&row[5], "jobs.template")? {
        Value::Null => Value::Null,
        stored => crate::ported::jobs::parse_template(&stored).ok_or_else(|| {
            crate::core::store::refuse("ZodError: a job's template is not one EO reads")
        })?,
    };
    let paused_reason = match &row[8] {
        Sql::Text(reason) if ["budget", "by hand", "watch"].contains(&reason.as_str()) => {
            json!(reason)
        }
        _ => Value::Null,
    };
    let runs_on = match &row[11] {
        Sql::Text(place) if place == "device" || place == "server" => json!(place),
        _ => json!(DEFAULT_JOB_RUNS_ON),
    };
    Ok(json!({
        "id": js(&row[0]),
        "projectId": js(&row[1]),
        "name": js(&row[2]),
        "trigger": trigger,
        "pipelineId": js(&row[4]),
        "template": template,
        "ownerId": js(&row[6]),
        "pausedAt": js(&row[7]),
        "pausedReason": paused_reason,
        "budgetPerOccurrenceCents": js(&row[9]),
        "maxItemsPerHour": js(&row[10]),
        "runsOn": runs_on,
        "workspaceId": js(&row[12]),
        "deletedAt": js(&row[13]),
        "createdAt": js(&row[14]),
        "updatedAt": js(&row[15]),
    }))
}

/// `getJob(db, id)` on a connection.
fn job_on(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    first(
        connection,
        &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE jobs.id = ?1"),
        &[bound(id)],
    )?
    .map(|row| job_of(&row))
    .transpose()
}

/// `getJob(db, id)`: the job, deleted or not.
pub fn get_job(store: &Store, id: &str) -> Outcome<Option<Value>> {
    store.read(|connection| job_on(connection, id))
}

/// `keptJob(db, jobId)`: a job the Jobs list keeps — not deleted, not a conversation's — or
/// `None`.
pub fn kept_job(store: &Store, job_id: &str) -> Outcome<Option<Value>> {
    let job = get_job(store, job_id)?;
    Ok(job.filter(|job| {
        field(job, "deletedAt").is_none_or(Value::is_null)
            && field(job, "trigger").and_then(|trigger| text(trigger, "kind"))
                != Some("from-discussion")
    }))
}

/// `runsOnOf(job)` (`jobs/placement.ts`): the place a job asks for, `device` for a row written
/// before there was a choice.
pub fn runs_on_of(job: &Value) -> Value {
    match field(job, "runsOn") {
        None | Some(Value::Null) => json!(DEFAULT_JOB_RUNS_ON),
        Some(place) => place.clone(),
    }
}

/// A field of a value, `null` where it has none.
fn of(value: &Value, key: &str) -> Value {
    field(value, key).cloned().unwrap_or(Value::Null)
}

/// `shapeOf(job)`: a job as a card describes one.
fn shape_of(job: &Value) -> Value {
    let template = match field(job, "template") {
        None | Some(Value::Null) => Value::Null,
        Some(template) => json!({
            "type": of(template, "type"),
            "title": of(template, "title"),
            "body": of(template, "body"),
        }),
    };
    json!({
        "name": of(job, "name"),
        "trigger": of(job, "trigger"),
        "pipelineId": of(job, "pipelineId"),
        "template": template,
        "budgetPerOccurrenceCents": of(job, "budgetPerOccurrenceCents"),
        "maxItemsPerHour": of(job, "maxItemsPerHour"),
        "runsOn": runs_on_of(job),
        "workspaceId": of(job, "workspaceId"),
    })
}

/// `triggerOfCard(trigger, standing)`: a card's trigger as `jobs:create` and `jobs:update` take
/// one; a schedule's grace left null is the standing schedule's, else EO's default.
pub fn trigger_of_card(trigger: &Value, standing: Option<&Value>) -> Value {
    match text(trigger, "kind") {
        Some("manual") => json!({ "kind": "manual" }),
        Some("schedule") => {
            let catch_up = match field(trigger, "catchUpWithinMinutes") {
                Some(minutes) if !minutes.is_null() => minutes.clone(),
                _ => match standing {
                    Some(standing) if text(standing, "kind") == Some("schedule") => {
                        of(standing, "catchUpWithinMinutes")
                    }
                    _ => eo_js::number_value(DEFAULT_CATCH_UP_MINUTES),
                },
            };
            json!({
                "kind": "schedule",
                "schedule": of(trigger, "schedule"),
                "timeZone": of(trigger, "timeZone"),
                "catchUpWithinMinutes": catch_up,
            })
        }
        Some("watch") => json!({
            "kind": "watch",
            "moduleId": of(trigger, "moduleId"),
            "inputs": of(trigger, "inputs"),
            "everyMinutes": of(trigger, "everyMinutes"),
            "waitWhileOpen": of(trigger, "waitWhileOpen"),
        }),
        _ => eo_js::undefined_value(),
    }
}

/// `editedTrigger(standing, edit)`: the trigger an update card saves, or the sentence refusing
/// it. A webhook job keeps its address and secret; no job becomes one on a card.
fn edited_trigger(standing: &Value, edit: &Value) -> Outcome<Result<Value, String>> {
    let edit_kind = template(field(edit, "kind"));
    if text(standing, "kind") == Some("webhook") {
        if edit_kind != "webhook" {
            return Ok(Err(format!(
                "This is a webhook job, and making it a {edit_kind} job would take away the address and signing secret its sender is configured with. A card changes only what a webhook job files, as `{{ \"kind\": \"webhook\", \"mapping\": … }}`."
            )));
        }
        let mapping = crate::ported::jobs::parse_mapping(field(edit, "mapping"))
            .ok_or_else(|| Thrown("ZodError: a webhook mapping EO cannot read".to_owned()))?;
        return Ok(Ok(json!({
            "kind": "webhook",
            "path": of(standing, "path"),
            "secret": of(standing, "secret"),
            "mapping": mapping,
        })));
    }
    if edit_kind == "webhook" {
        return Ok(Err(
            "This is not a webhook job, and a card does not make one a webhook job.".to_owned(),
        ));
    }
    Ok(Ok(trigger_of_card(edit, Some(standing))))
}

/// `same(a, b)`: two values the same whatever order their keys were written in, a number by its
/// value (`canonical(a) === canonical(b)`).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| same(value, other)))
        }
        _ => a == b,
    }
}

/// `a !== b` for two values a column or a card holds.
fn differs(a: &Value, b: &Value) -> bool {
    !super::same(Some(a), Some(b))
}

/// `jobUpdatePayload(job, card)`: what an update card asks `jobs:update` for — only what it would
/// actually change — or the sentence refusing its trigger.
pub fn job_update_payload(job: &Value, card: &Value) -> Outcome<Result<Value, String>> {
    let standing = shape_of(job);
    let mut payload = Map::new();
    payload.insert("jobId".into(), of(job, "id"));
    if let Some(name) = field(card, "name").filter(|name| !name.is_null())
        && Some(crate::ported::js_trim(&template(Some(name)))) != text(&standing, "name")
    {
        payload.insert("name".into(), name.clone());
    }
    if let Some(edit) = field(card, "trigger").filter(|edit| !edit.is_null()) {
        let trigger = match edited_trigger(&of(job, "trigger"), edit)? {
            Ok(trigger) => trigger,
            Err(refused) => return Ok(Err(refused)),
        };
        if !same(&trigger, &of(job, "trigger")) {
            payload.insert("trigger".into(), trigger);
        }
    }
    if let Some(pipeline) = field(card, "pipelineId").filter(|pipeline| !pipeline.is_null())
        && differs(pipeline, &of(&standing, "pipelineId"))
    {
        payload.insert("pipelineId".into(), pipeline.clone());
    }
    if let Some(given) = field(card, "template").filter(|given| !given.is_null())
        && !same(given, &of(&standing, "template"))
    {
        payload.insert("template".into(), given.clone());
    }
    // A limit or a repository the card clears is written as null; the place is never cleared.
    let cleared = |given: &Value| {
        if given.as_str() == Some(JOB_CARD_CLEAR) {
            Value::Null
        } else {
            given.clone()
        }
    };
    for (key, clears) in [
        ("budgetPerOccurrenceCents", true),
        ("maxItemsPerHour", true),
        ("runsOn", false),
        ("workspaceId", true),
    ] {
        let Some(given) = field(card, key).filter(|given| !given.is_null()) else {
            continue;
        };
        let value = if clears {
            cleared(given)
        } else {
            given.clone()
        };
        if differs(&value, &of(&standing, key)) {
            payload.insert(key.into(), value);
        }
    }
    Ok(Ok(Value::Object(payload)))
}

/// `changesSomething(payload)`.
fn changes_something(payload: &Value) -> bool {
    payload
        .as_object()
        .is_some_and(|fields| fields.keys().any(|key| key != "jobId"))
}

/// `shapeAfter(job, payload)`: the job as an update would leave it.
fn shape_after(job: &Value, payload: &Value) -> Value {
    let standing = shape_of(job);
    let mut after = Map::new();
    after.insert(
        "name".into(),
        match field(payload, "name") {
            Some(Value::String(name)) => json!(crate::ported::js_trim(name)),
            _ => of(&standing, "name"),
        },
    );
    for key in [
        "trigger",
        "pipelineId",
        "template",
        "budgetPerOccurrenceCents",
        "maxItemsPerHour",
        "runsOn",
        "workspaceId",
    ] {
        let value = match field(payload, key) {
            // `payload.trigger ?? standing.trigger`, `payload.runsOn ?? standing.runsOn`.
            Some(Value::Null) if key == "trigger" || key == "runsOn" => of(&standing, key),
            Some(given) => given.clone(),
            None => of(&standing, key),
        };
        after.insert(key.into(), value);
    }
    Value::Object(after)
}

/// `NO_CHANGE(name)`.
fn no_change(name: &str) -> String {
    format!("“{name}” already is what the card says, so there is nothing to change.")
}

/// `getPipeline(db, id)`'s name and whether it is archived.
fn pipeline(store: &Store, id: &str) -> Outcome<Option<(Value, bool)>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT name, archived_at FROM pipelines WHERE pipelines.id = ?1",
            &[bound(id)],
        )?
        .map(|row| (js(&row[0]), !js(&row[1]).is_null())))
    })
}

/// `getProject(db, id)`'s name and whether it is archived.
fn project(store: &Store, id: &str) -> Outcome<Option<(Value, bool)>> {
    store.read(|connection| {
        Ok(first(
            connection,
            "SELECT name, archived_at FROM projects WHERE projects.id = ?1",
            &[bound(id)],
        )?
        .map(|row| (js(&row[0]), !js(&row[1]).is_null())))
    })
}

/// `getModule(db, id)`, as the watch intake reads one.
fn module(store: &Store, id: &str) -> Outcome<Option<crate::core::jobs::rows::Module>> {
    store.read(|connection| crate::core::jobs::rows::module(connection, id))
}

/// `pipelineRefusal(db, pipelineId)`: why a pipeline cannot be named on a job card, or `None`.
fn pipeline_refusal(store: &Store, pipeline_id: &str) -> Outcome<Option<String>> {
    let found = pipeline(store, pipeline_id)?;
    if matches!(found, Some((_, false))) {
        return Ok(None);
    }
    Ok(Some(format!(
        "No card was offered: there is no pipeline with the ID \"{pipeline_id}\"{}. Read the pipelines with `pipelines_list` and name one by the ID it gives.",
        if found.is_none() {
            ""
        } else {
            " that has not been deleted"
        }
    )))
}

/// `watchRefusal(db, trigger)`: why a watch trigger's module cannot be named, or `None`.
fn watch_refusal(store: &Store, trigger: &Value) -> Outcome<Option<String>> {
    if text(trigger, "kind") != Some("watch") {
        return Ok(None);
    }
    let Some(module_id) = field(trigger, "moduleId") else {
        return Ok(None);
    };
    let module_id = template(Some(module_id));
    let found = module(store, &module_id)?;
    Ok(
        crate::core::jobs::watch::unfit_watch_module(found.as_ref(), &module_id)
            .map(|unfit| format!("No card was offered: {unfit}")),
    )
}

/// `NO_JOB(jobId)`.
fn no_job(job_id: &str) -> String {
    format!(
        "No card was offered: there is no job with the ID \"{job_id}\" on the Jobs list — it was deleted, it never existed, or it is a conversation's job, which ends with its conversation. Read the jobs with `jobs_list` or `job_get` and name one by the ID it gives."
    )
}

/// `jobCardRefusal(db, card)`: why a job card cannot be offered at all, or `None`.
pub fn job_card_refusal(store: &Store, card: &Value) -> Outcome<Option<String>> {
    if text(card, "kind") == Some("jobCreate") {
        let project_id = template(field(card, "projectId"));
        let found = project(store, &project_id)?;
        if !matches!(found, Some((_, false))) {
            return Ok(Some(format!(
                "No card was offered: there is no project with the ID \"{project_id}\"{}. Read the projects with `projects_list` and name one by the ID it gives.",
                if found.is_none() {
                    ""
                } else {
                    " that has not been archived"
                }
            )));
        }
        if let Some(refused) = pipeline_refusal(store, &template(field(card, "pipelineId")))? {
            return Ok(Some(refused));
        }
        return watch_refusal(store, &of(card, "trigger"));
    }
    let job_id = template(field(card, "jobId"));
    let Some(job) = kept_job(store, &job_id)? else {
        return Ok(Some(no_job(&job_id)));
    };
    let trigger_kind = field(&job, "trigger").and_then(|trigger| text(trigger, "kind"));
    if text(card, "kind") == Some("jobWebhook") && trigger_kind != Some("webhook") {
        return Ok(Some(format!(
            "No card was offered: “{}” is not a webhook job, so it has no secret to replace and nothing to send a test event to.",
            template(field(&job, "name"))
        )));
    }
    if text(card, "kind") != Some("jobUpdate") {
        return Ok(None);
    }
    if let Some(pipeline_id) = field(card, "pipelineId").filter(|id| !id.is_null())
        && let Some(refused) = pipeline_refusal(store, &template(Some(pipeline_id)))?
    {
        return Ok(Some(refused));
    }
    if let Some(trigger) = field(card, "trigger").filter(|trigger| !trigger.is_null())
        && let Some(refused) = watch_refusal(store, trigger)?
    {
        return Ok(Some(refused));
    }
    Ok(match job_update_payload(&job, card)? {
        Err(refused) => Some(format!("No card was offered: {refused}")),
        Ok(payload) if changes_something(&payload) => None,
        Ok(_) => Some(format!(
            "No card was offered: {}",
            no_change(&template(field(&job, "name")))
        )),
    })
}

/// `minutes(count)`.
fn minutes(count: &Value) -> String {
    if count.as_f64() == Some(1.0) {
        "1 minute".to_owned()
    } else {
        format!("{} minutes", template(Some(count)))
    }
}

/// `money(cents)`: `$${(cents / 100).toFixed(2)}`.
fn money(cents: &Value) -> String {
    format!("${:.2}", cents.as_f64().unwrap_or(f64::NAN) / 100.0)
}

/// `triggerWords(trigger)`: a trigger in words, with its time zone where it has one, and never a
/// webhook's secret.
fn trigger_words(trigger: &Value) -> Outcome<String> {
    let described =
        core_schemas_jobs_rs::port::describe_job_trigger(trigger.clone()).map_err(thrown)?;
    Ok(match text(trigger, "kind") {
        Some("schedule") => format!(
            "{described}, {} — a missed time is still run within {}",
            template(field(trigger, "timeZone")),
            minutes(&of(trigger, "catchUpWithinMinutes"))
        ),
        Some("webhook") => format!(
            "{described}, at {}",
            core_webhook_rs::port::webhook_path(template(field(trigger, "path")))
                .map_err(thrown)?
        ),
        _ => described,
    })
}

/// `mappingWords(trigger)`: what each part of a webhook job's item is filled from.
fn mapping_words(trigger: &Value) -> String {
    let mapping = of(trigger, "mapping");
    let mut parts = Vec::new();
    for (key, words) in [
        ("title", "title"),
        ("body", "body"),
        ("eventKey", "event key"),
    ] {
        if let Some(pointer) = field(&mapping, key).filter(|pointer| !pointer.is_null()) {
            parts.push(format!("{words} from {}", template(Some(pointer))));
        }
    }
    let empty = Map::new();
    for (name, pointer) in js_entries(
        field(&mapping, "spec")
            .and_then(Value::as_object)
            .unwrap_or(&empty),
    ) {
        parts.push(format!("{name} from {}", template(Some(pointer))));
    }
    if parts.is_empty() {
        "Nothing — the template as it is".to_owned()
    } else {
        parts.join(", ")
    }
}

/// `repositoryWords(db, workspaceId)`: the repository a job names, by name where it is here.
fn repository_words(store: &Store, workspace_id: &Value) -> Outcome<String> {
    let Some(id) = workspace_id.as_str() else {
        return Ok("None named — the project's only repository, if it has one".to_owned());
    };
    let found = store.read(|connection| crate::core::jobs::item::workspace(connection, id))?;
    Ok(found.map_or_else(
        || format!("{id}, which no longer exists"),
        |workspace| workspace.label,
    ))
}

/// One line of a job card: what the Job page calls the field, and its value in words.
fn line(label: &str, value: impl Into<String>) -> Value {
    json!({ "label": label, "value": value.into() })
}

/// `linesOf(db, shape)`: a job, line by line, as a job card shows it.
fn lines_of(store: &Store, shape: &Value) -> Outcome<Vec<Value>> {
    let trigger = of(shape, "trigger");
    let pipeline_id = of(shape, "pipelineId");
    let named = match pipeline_id.as_str() {
        None => None,
        Some(id) => pipeline(store, id)?.map(|(name, _)| name),
    };
    let mut lines = vec![
        line("Name", template(field(shape, "name"))),
        line("Trigger", trigger_words(&trigger)?),
    ];
    if text(&trigger, "kind") == Some("watch") {
        let module_id = template(field(&trigger, "moduleId"));
        let name = module(store, &module_id)?.map_or(module_id, |module| module.name);
        let empty = Map::new();
        let inputs: Vec<String> = js_entries(
            field(&trigger, "inputs")
                .and_then(Value::as_object)
                .unwrap_or(&empty),
        )
        .into_iter()
        .map(|(name, value)| {
            format!(
                "{name} = {}",
                crate::ported::agents_writes::js_stringify(value)
            )
        })
        .collect();
        let waits = crate::ported::js::truthy(&of(&trigger, "waitWhileOpen"));
        lines.push(line("Module", name));
        lines.push(line(
            "Inputs",
            if inputs.is_empty() {
                "None — the module's defaults".to_owned()
            } else {
                inputs.join(", ")
            },
        ));
        lines.push(line("Checks every", minutes(&of(&trigger, "everyMinutes"))));
        lines.push(line(
            "Wait while open",
            if waits {
                "Yes — no check while an item it filed is unfinished"
            } else {
                "No"
            },
        ));
    }
    if text(&trigger, "kind") == Some("webhook") {
        lines.push(line("From the event", mapping_words(&trigger)));
    }
    let template_of = of(shape, "template");
    let none_or = |key: &str| match field(&template_of, key) {
        None | Some(Value::Null) => "None".to_owned(),
        value => template(value),
    };
    lines.push(line(
        "Pipeline",
        match (&pipeline_id, named) {
            (Value::Null, _) => "None".to_owned(),
            (_, Some(name)) => template(Some(&name)),
            (id, None) => template(Some(id)),
        },
    ));
    lines.push(line("Template type", none_or("type")));
    lines.push(line("Title", none_or("title")));
    lines.push(line("Body", none_or("body")));
    let budget = of(shape, "budgetPerOccurrenceCents");
    lines.push(line(
        "Budget per run",
        if budget.is_null() {
            "None".to_owned()
        } else {
            money(&budget)
        },
    ));
    let cap = of(shape, "maxItemsPerHour");
    lines.push(line(
        "Items an hour",
        if cap.is_null() {
            "No cap".to_owned()
        } else {
            format!("At most {}", template(Some(&cap)))
        },
    ));
    lines.push(line(
        "Runs on",
        if text(shape, "runsOn") == Some("server") {
            "The organisation server"
        } else {
            "This machine"
        },
    ));
    lines.push(line(
        "Repository",
        repository_words(store, &of(shape, "workspaceId"))?,
    ));
    Ok(lines)
}

/// The value of a line by its label, `—` where there is none.
fn value_of(lines: &[Value], label: &str) -> String {
    lines
        .iter()
        .find(|line| text(line, "label") == Some(label))
        .map_or_else(|| "—".to_owned(), |line| template(field(line, "value")))
}

/// `changesOf(db, job, payload)`: each line an update changes, as it is and as it would be.
fn changes_of(store: &Store, job: &Value, payload: &Value) -> Outcome<Vec<Value>> {
    let before = lines_of(store, &shape_of(job))?;
    let after = lines_of(store, &shape_after(job, payload))?;
    let mut labels: Vec<String> = Vec::new();
    for line in before.iter().chain(&after) {
        let label = template(field(line, "label"));
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    Ok(labels
        .into_iter()
        .map(|label| {
            let was = value_of(&before, &label);
            let is = value_of(&after, &label);
            (label, was, is)
        })
        .filter(|(_, was, is)| was != is)
        .map(|(label, was, is)| json!({ "label": label, "before": was, "after": is }))
        .collect())
}

/// `createdJobSaid(job, notice)`: the sentence filed under a create card once it is done.
pub fn created_job_said(job: &Value, notice: Option<&Value>) -> String {
    let made = format!(
        "Created the job “{}” (job {}).",
        template(field(job, "name")),
        template(field(job, "id"))
    );
    match notice {
        Some(Value::String(notice)) if !notice.is_empty() => format!("{made} {notice}"),
        _ => made,
    }
}

/// `filedItemSaid(item)`: the sentence filed under a test event card when its event filed an item.
pub fn filed_item_said(item: &Value) -> String {
    format!(
        "It filed {} (item {}).",
        template(field(item, "key")),
        template(field(item, "id"))
    )
}

/// `/\((word) ([^)\s]+)\)/.exec(said)?.[1]`.
fn said_id<'a>(said: &'a str, word: &str) -> Option<&'a str> {
    let opening = format!("({word} ");
    let mut from = 0;
    while let Some(at) = said[from..].find(&opening) {
        let start = from + at + opening.len();
        let rest = &said[start..];
        let end = rest
            .find(|c: char| c == ')' || eo_js::is_js_whitespace(c))
            .unwrap_or(rest.len());
        if end > 0 && rest[end..].starts_with(')') {
            return Some(&rest[..end]);
        }
        from = from + at + 1;
    }
    None
}

/// What pressing the card came to, where it was done: the sentence filed under it.
fn done_said(outcome: Option<&Value>) -> Option<String> {
    let outcome = outcome?;
    if !crate::ported::js::truthy(&of(outcome, "done")) {
        return None;
    }
    Some(template(field(outcome, "said")))
}

/// `createdJobOf(db, outcome)`: the job a done create card names, where the Jobs list keeps it.
fn created_job_of(store: &Store, outcome: Option<&Value>) -> Outcome<Value> {
    let Some(said) = done_said(outcome) else {
        return Ok(Value::Null);
    };
    let Some(id) = said_id(&said, "job") else {
        return Ok(Value::Null);
    };
    Ok(kept_job(store, id)?.map_or(
        Value::Null,
        |job| json!({ "jobId": of(&job, "id"), "name": of(&job, "name") }),
    ))
}

/// `filedItemOf(db, outcome)`: the item a done test event card names, where it is still here.
fn filed_item_of(store: &Store, outcome: Option<&Value>) -> Outcome<Value> {
    let Some(said) = done_said(outcome) else {
        return Ok(Value::Null);
    };
    let Some(id) = said_id(&said, "item") else {
        return Ok(Value::Null);
    };
    Ok(get_item(store, id)?.map_or(
        Value::Null,
        |item| json!({ "itemId": of(&item, "id"), "itemKey": of(&item, "key") }),
    ))
}

/// `liveItemsOf(db, job)`: the items a job filed that are not archived, each once.
fn live_items_of(store: &Store, job_id: &str) -> Outcome<f64> {
    let ids: Vec<String> = store.read(|connection| {
        Ok(all(
            connection,
            "SELECT item_id FROM job_occurrences WHERE (job_occurrences.job_id = ?1 AND job_occurrences.status = 'fired') \
             ORDER BY job_occurrences.due_at, job_occurrences.id",
            &[bound(job_id)],
        )?
        .iter()
        .filter_map(|row| js(&row[0]).as_str().map(str::to_owned))
        .collect())
    })?;
    let mut seen: Vec<&String> = Vec::new();
    let mut live = 0.0;
    for id in &ids {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        if get_item(store, id)?
            .is_some_and(|item| field(&item, "archivedAt").is_none_or(Value::is_null))
        {
            live += 1.0;
        }
    }
    Ok(live)
}

/// `shapeOfCreate(card)`: the job a create card would make.
fn shape_of_create(card: &Value) -> Value {
    json!({
        "name": crate::ported::js_trim(text(card, "name").unwrap_or_default()),
        "trigger": trigger_of_card(&of(card, "trigger"), None),
        "pipelineId": of(card, "pipelineId"),
        "template": of(card, "template"),
        "budgetPerOccurrenceCents": of(card, "budgetPerOccurrenceCents"),
        "maxItemsPerHour": of(card, "maxItemsPerHour"),
        "runsOn": match field(card, "runsOn") {
            None | Some(Value::Null) => json!(DEFAULT_JOB_RUNS_ON),
            Some(place) => place.clone(),
        },
        "workspaceId": of(card, "workspaceId"),
    })
}

/// `jobCardDetail(db, card, outcome)`: what a job card shows, read now, as `{ detail }`, or
/// `{ problem }` for a card whose project or job has gone since.
pub fn job_card_detail(store: &Store, card: &Value, outcome: Option<&Value>) -> Outcome<Value> {
    let kind = of(card, "kind");
    if text(card, "kind") == Some("jobCreate") {
        let Some((project_name, _)) = project(store, &template(field(card, "projectId")))? else {
            return Ok(json!({ "problem": "The project this card was about no longer exists." }));
        };
        let shape = shape_of_create(card);
        return Ok(json!({
            "detail": {
                "kind": kind,
                "projectName": project_name,
                "name": of(&shape, "name"),
                "lines": lines_of(store, &shape)?,
                "created": created_job_of(store, outcome)?,
            },
        }));
    }
    let Some(job) = kept_job(store, &template(field(card, "jobId")))? else {
        return Ok(
            json!({ "problem": "The job this card was about is not on the Jobs list any more." }),
        );
    };
    let name = template(field(&job, "name"));
    let job_id = of(&job, "id");
    match text(card, "kind") {
        Some("jobDelete") => Ok(json!({
            "detail": {
                "kind": kind,
                "jobId": job_id,
                "jobName": name,
                "lines": lines_of(store, &shape_of(&job))?,
                "itemCount": eo_js::number_value(live_items_of(store, &template(Some(&job_id)))?),
            },
        })),
        Some("jobWebhook") => {
            let trigger = of(&job, "trigger");
            if text(&trigger, "kind") != Some("webhook") {
                return Ok(
                    json!({ "problem": format!("“{name}” is not a webhook job any more.") }),
                );
            }
            let address = core_webhook_rs::port::webhook_path(template(field(&trigger, "path")))
                .map_err(thrown)?;
            let filed = if text(card, "action") == Some("testEvent") {
                filed_item_of(store, outcome)?
            } else {
                Value::Null
            };
            Ok(json!({
                "detail": {
                    "kind": kind,
                    "jobId": job_id,
                    "jobName": name,
                    "action": of(card, "action"),
                    "address": address,
                    "filed": filed,
                },
            }))
        }
        Some("jobUpdate") => {
            let payload = match job_update_payload(&job, card)? {
                Ok(payload) => payload,
                Err(refused) => return Ok(json!({ "problem": refused })),
            };
            if !changes_something(&payload) {
                return Ok(json!({ "problem": no_change(&name) }));
            }
            Ok(json!({
                "detail": {
                    "kind": kind,
                    "jobId": job_id,
                    "jobName": name,
                    "changes": changes_of(store, &job, &payload)?,
                },
            }))
        }
        // The schema admits no other job card; the TypeScript's switch answers `undefined`.
        _ => Ok(eo_js::undefined_value()),
    }
}

/// `described(lines)`.
fn described(lines: &Value) -> String {
    lines
        .as_array()
        .into_iter()
        .flatten()
        .map(|line| {
            format!(
                "{}: {}",
                template(field(line, "label")),
                template(field(line, "value"))
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// `jobCardBody(db, card)`: what a job card says in prose — what a later turn reads back.
pub fn job_card_body(store: &Store, card: &Value) -> Outcome<String> {
    let read = job_card_detail(store, card, None)?;
    let Some(detail) = field(&read, "detail") else {
        return Ok(template(field(&read, "problem")));
    };
    Ok(match text(detail, "kind") {
        Some("jobCreate") => format!(
            "**Create** the job “{}” on {}. {}. Nothing is made until Create job is pressed on the card.",
            template(field(detail, "name")),
            template(field(detail, "projectName")),
            described(&of(detail, "lines"))
        ),
        Some("jobUpdate") => format!(
            "**Change** the job “{}”: {}. Nothing changes until Save job is pressed on the card.",
            template(field(detail, "jobName")),
            field(detail, "changes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|change| format!(
                    "{} {} → {}",
                    template(field(change, "label")),
                    template(field(change, "before")),
                    template(field(change, "after"))
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ),
        Some("jobDelete") => {
            let count = of(detail, "itemCount");
            format!(
                "**Delete** the job “{}”. It fires nothing again; the person chooses on the card whether its {} kept or archived. Nothing is deleted until Delete job is pressed on the card.",
                template(field(detail, "jobName")),
                if count.as_f64() == Some(1.0) {
                    "item is".to_owned()
                } else {
                    format!("{} items are", number(count.as_f64().unwrap_or(f64::NAN)))
                }
            )
        }
        Some("jobWebhook") => {
            let name = template(field(detail, "jobName"));
            if text(detail, "action") == Some("regenerateSecret") {
                format!(
                    "**Regenerate the signing secret** of “{name}”. The old secret stops working the moment the button is pressed, so every sender still signing with it is refused until it is given the new one, which the person reads on the Job page. Nothing changes until Regenerate secret is pressed on the card."
                )
            } else {
                format!(
                    "**Send a test event** to “{name}”, through its webhook at {}, signed with its own secret. It may file an item on its pipeline. Nothing is sent until Send test event is pressed on the card.",
                    template(field(detail, "address"))
                )
            }
        }
        _ => String::new(),
    })
}
