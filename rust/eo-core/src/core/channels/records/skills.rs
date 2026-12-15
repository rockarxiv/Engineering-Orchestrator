//! `skills:restoreVersion` (`ipc/skillCommands.ts`, EO-714, EO-728): an earlier version put back
//! as a new one naming whoever restored it, on whichever installation holds the skill — the
//! organisation's record for one of a moved project or its published packs section, through the
//! device record the supervisor installed; this database for every other.

use serde_json::{Value, json};

use crate::core::channels::checks::Checked;
use crate::core::store::{Outcome, Store};
use crate::ported::{expected, object};

/// `{ id, versionId, ...ACTING_AGENT }`.
pub struct RestoreVersion {
    pub id: String,
    pub version_id: String,
    pub acting_agent_id: Option<String>,
}

/// The payload, in zod's words.
pub fn check(payload: Option<&Value>) -> Checked<RestoreVersion> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let string = |key: &str, issues: &mut Vec<String>| match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let id = string("id", &mut issues);
    let version_id = string("versionId", &mut issues);
    let acting = crate::core::channels::checks::acting_agent(fields, &mut issues);
    match (id, version_id, acting) {
        (Some(id), Some(version_id), Some(acting_agent_id)) if issues.is_empty() => {
            Ok(RestoreVersion {
                id,
                version_id,
                acting_agent_id,
            })
        }
        _ => Err(issues),
    }
}

/// `skillAuthorFromActingAgent(actingAgentId)`.
fn author_of(acting_agent_id: Option<&String>) -> Value {
    match acting_agent_id {
        None => json!({ "kind": "person" }),
        Some(agent) => json!({ "kind": "agent", "agentId": agent }),
    }
}

/// `restoreSkillVersionCommand(db, input, record)` with its registration's `announcePipeline`.
pub async fn restore_version(store: &Store, input: RestoreVersion) -> Outcome<Value> {
    let record = crate::core::record::device_record::installed();
    let remote = match &record {
        Some(record) if !record.is_the_record() => store.read(|connection| {
            crate::core::door::skill_held_by_the_record(connection, &input.id)
        })?,
        _ => false,
    };
    let answer = match record.filter(|_| remote) {
        Some(record) => {
            let mut request = json!({ "id": input.id, "versionId": input.version_id });
            if let Some(agent) = &input.acting_agent_id {
                request["actingAgentId"] = json!(agent);
            }
            record.restore_skill_version(&request).await?
        }
        None => {
            let at = json!(store.now());
            let author = author_of(input.acting_agent_id.as_ref());
            let result = crate::core::repo::skills::restore_skill_version(
                store,
                &input.id,
                &input.version_id,
                &at,
                &author,
            )?;
            if result["ok"] == true {
                json!({ "skill": result["skill"], "problem": null })
            } else {
                json!({ "skill": null, "problem": result["problem"] })
            }
        }
    };
    store.push("config:changed", json!({}));
    Ok(answer)
}
