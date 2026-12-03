//! `record/stepAgentsHere.ts`: a step of a record-held pipeline that names an agent this machine
//! does not have (EO-877). The machine does not run that step, nothing stands in for it, and the
//! person is told once, as a message, until the agent arrives or the step names another.

use serde_json::{Value, json};

use crate::core::repo::agents::get_agent;
use crate::core::repo::pipelines::{get_pipeline, get_step, list_steps_for_pipeline};
use crate::core::store::messages::{
    insert_message, mark_messages_about_resolved, open_message_about,
};
use crate::core::store::sql::{all, bound};
use crate::core::store::{Outcome, Store};

/// `STEP_AGENT_MISSING_HERE`.
pub const STEP_AGENT_MISSING_HERE: &str = "step_agent_missing_here";

/// What the step says after the agent, in both notices.
const TAIL: &str = "this machine does not have, so this machine does not run that step. No other agent stands in for it. It runs here once the agent arrives — ask whoever manages your organisation's agents to publish it — or once the step names an agent this machine has.";

/// `stepsInUse(db, pipelineId)`: the agent steps of the live graph and of every older version
/// unfinished work stands on, as `{ id, name, agentId }`.
fn steps_in_use(db: &Store, pipeline_id: &str) -> Outcome<Vec<(String, String, String)>> {
    db.read(|connection| {
        let mut steps = Vec::new();
        for step in list_steps_for_pipeline(connection, pipeline_id)? {
            if step["type"] == json!("agent")
                && let Some(agent) = step["agentId"].as_str()
            {
                steps.push((
                    step["id"].as_str().unwrap_or_default().to_owned(),
                    step["name"].as_str().unwrap_or_default().to_owned(),
                    agent.to_owned(),
                ));
            }
        }
        let older = crate::ported::knowledge::older_versions_in_use(connection, pipeline_id)
            .map_err(crate::core::store::refuse)?;
        for (_, version_steps, _) in older {
            for step in version_steps {
                if step.kind == "agent"
                    && let Some(agent) = step.agent_id
                {
                    steps.push((step.id, step.name, agent));
                }
            }
        }
        Ok(steps)
    })
}

fn subject_of(pipeline_id: &str, step_id: &str, agent_id: &str) -> String {
    format!("{pipeline_id}|{step_id}|{agent_id}")
}

fn agent_here(db: &Store, agent_id: &str) -> Outcome<bool> {
    Ok(db
        .read(|connection| get_agent(connection, agent_id))?
        .is_some())
}

fn signed_in_person(db: &Store) -> Outcome<String> {
    db.read(crate::core::jobs::rows::signed_in_person_id)
}

fn pipeline_name(db: &Store, pipeline_id: &str) -> Outcome<Option<String>> {
    Ok(db
        .read(|connection| get_pipeline(connection, pipeline_id))?
        .and_then(|pipeline| pipeline["name"].as_str().map(str::to_owned)))
}

fn tell(db: &Store, subject: &str, body: String, now: &Value) -> Outcome<()> {
    insert_message(
        db,
        &json!({
            "recipientId": signed_in_person(db)?,
            "source": STEP_AGENT_MISSING_HERE,
            "subject": subject,
            "body": body,
        }),
        Some(now),
        None,
    )?;
    Ok(())
}

/// `noticeMissingStepAgents(db, pipeline, now)`: whether anybody was told.
pub fn notice_missing_step_agents(db: &Store, pipeline: &Value, now: &Value) -> Outcome<bool> {
    let pipeline_id = pipeline["id"].as_str().unwrap_or_default().to_owned();
    let mut told = false;
    let name = match pipeline_name(db, &pipeline_id)? {
        Some(name) => name,
        None => pipeline["name"].as_str().unwrap_or_default().to_owned(),
    };
    for (step_id, step_name, agent_id) in steps_in_use(db, &pipeline_id)? {
        if agent_here(db, &agent_id)? {
            continue;
        }
        let subject = subject_of(&pipeline_id, &step_id, &agent_id);
        if open_message_about(db, STEP_AGENT_MISSING_HERE, &subject)?.is_some() {
            continue;
        }
        let named = pipeline
            .get("stepAgents")
            .and_then(|agents| agents.get(&agent_id))
            .filter(|named| named.is_object());
        let agent = match named {
            None => "an agent".to_owned(),
            Some(named) => format!(
                "**{}**, a \"{}\" agent",
                super::remote_record::text_of(named, "name"),
                super::remote_record::text_of(named, "kind")
            ),
        };
        tell(
            db,
            &subject,
            format!("\"{step_name}\" on the \"{name}\" pipeline runs {agent} {TAIL}"),
            now,
        )?;
        told = true;
    }
    Ok(told)
}

/// `noticeOfferedAgentMissing(db, item, offer, now)`: an offer naming an agent this machine does
/// not have; whether the person was told.
pub fn notice_offered_agent_missing(
    db: &Store,
    item: &Value,
    offer: &Value,
    now: &Value,
) -> Outcome<bool> {
    let Some(pipeline_id) = item["pipelineId"].as_str() else {
        return Ok(false);
    };
    let agent_id = offer["agentId"].as_str().unwrap_or_default();
    if agent_here(db, agent_id)? {
        return Ok(false);
    }
    let step_id = offer["stepId"].as_str().unwrap_or_default();
    let subject = subject_of(pipeline_id, step_id, agent_id);
    if open_message_about(db, STEP_AGENT_MISSING_HERE, &subject)?.is_some() {
        return Ok(false);
    }
    let step = db.read(|connection| get_step(connection, step_id))?;
    let defined = |key: &str| {
        offer
            .get(key)
            .filter(|value| !crate::core::unported::is_undefined(value))
    };
    let agent = match defined("agentName") {
        None => "an agent".to_owned(),
        Some(name) => match defined("agentKind") {
            None => format!("**{}**", super::remote_record::js_text(name)),
            Some(kind) => format!(
                "**{}**, a \"{}\" agent",
                super::remote_record::js_text(name),
                super::remote_record::js_text(kind)
            ),
        },
    };
    let step_name = step
        .and_then(|step| step["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "A step".to_owned());
    let pipeline = pipeline_name(db, pipeline_id)?.unwrap_or_else(|| "organisation's".to_owned());
    tell(
        db,
        &subject,
        format!("\"{step_name}\" on the \"{pipeline}\" pipeline runs {agent} {TAIL}"),
        now,
    )?;
    Ok(true)
}

/// `settleMissingStepAgents(db, now)`: each notice whose agent has arrived, or whose step no
/// longer names it and has nothing standing on it, resolved; whether any was.
pub fn settle_missing_step_agents(db: &Store, now: &Value) -> Outcome<bool> {
    let subjects: Vec<String> = db.read(|connection| {
        Ok(all(
            connection,
            "SELECT DISTINCT subject FROM messages WHERE (messages.source = ?1 AND messages.handled_at IS NULL \
             AND messages.subject IS NOT NULL)",
            &[bound(STEP_AGENT_MISSING_HERE)],
        )?
        .into_iter()
        .filter_map(|row| crate::core::store::sql::text(&row[0]))
        .collect())
    })?;
    let mut settled = false;
    for subject in subjects {
        let mut parts = subject.split('|');
        let pipeline_id = parts.next().unwrap_or_default();
        let step_id = parts.next().unwrap_or_default();
        let agent_id = parts.next().unwrap_or_default();
        let named = steps_in_use(db, pipeline_id)?
            .iter()
            .any(|(id, _, agent)| id == step_id && agent == agent_id);
        let still_missing =
            !agent_here(db, agent_id)? && (named || items_stand_on(db, pipeline_id, step_id)?);
        if !still_missing {
            let resolved =
                mark_messages_about_resolved(db, STEP_AGENT_MISSING_HERE, &subject, Some(now))?;
            if resolved
                .as_array()
                .is_some_and(|resolved| !resolved.is_empty())
            {
                settled = true;
            }
        }
    }
    Ok(settled)
}

/// `itemsStandOn(db, pipelineId, stepId)`: an unarchived item of this pipeline on the step.
fn items_stand_on(db: &Store, pipeline_id: &str, step_id: &str) -> Outcome<bool> {
    db.read(|connection| {
        Ok(!all(
            connection,
            "SELECT id FROM items WHERE (items.step_id = ?1 AND items.pipeline_id = ?2 AND items.archived_at IS NULL)",
            &[bound(step_id), bound(pipeline_id)],
        )?
        .is_empty())
    })
}
