//! Who is asking, and what they may do (`record/stepAuthority.ts`, EO-368): a device's person, the
//! person holding an item, and the record's judgement of an act on a step that waits on a group.

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::core::channels::commands::field;
use crate::core::channels::identity::people::get_person;
use crate::core::repo;
use crate::core::store::sql::{all, bind, bound, first, js};

/// `SOMEONE_ELSE` (`packages/core/src/record.ts`): the name of a person there is no name for.
pub const SOMEONE_ELSE: &str = "someone else";

/// `personOfDevice(db, deviceId)`: the person a device signs in as; `None` for a device this
/// record has no row for, or one whose person is gone.
pub fn person_of_device(
    connection: &Connection,
    device_id: &str,
) -> rusqlite::Result<Option<Value>> {
    let Some(row) = first(
        connection,
        "SELECT devices.person_id FROM devices INNER JOIN people ON people.id = devices.person_id WHERE devices.id = ?1",
        &[bound(device_id)],
    )?
    else {
        return Ok(None);
    };
    match js(&row[0]) {
        Value::String(person_id) => get_person(connection, &person_id),
        _ => Ok(None),
    }
}

/// `holderView(db, assigneeId)`: who holds an item, by name; `null` for nobody.
pub fn holder_view(connection: &Connection, assignee_id: &Value) -> rusqlite::Result<Value> {
    let Some(id) = assignee_id.as_str() else {
        return Ok(Value::Null);
    };
    let name = get_person(connection, id)?
        .and_then(|person| field(&person, "name").as_str().map(str::to_owned))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| SOMEONE_ELSE.to_owned());
    Ok(json!({ "id": id, "name": name }))
}

/// `holderOf(db, assigneeId)`: the holder as a command's result carries it.
pub fn holder_of(connection: &Connection, assignee_id: &Value) -> rusqlite::Result<Value> {
    Ok(json!({ "person": holder_view(connection, assignee_id)? }))
}

/// The group an item's human step waits on (`groupStepOf`): its name and who is in it.
pub struct GroupStep {
    pub name: String,
    pub member_ids: Vec<Value>,
}

/// `groupStepOf(db, item)`: `None` for a step an agent owns, one a person owns, or one whose
/// group is gone.
pub fn group_step_of(connection: &Connection, item: &Value) -> rusqlite::Result<Option<GroupStep>> {
    let Some(step) = repo::versions::step_for_item(connection, item)? else {
        return Ok(None);
    };
    let owner = field(&step, "ownerGroupId");
    if field(&step, "type") != "user" || owner.is_null() {
        return Ok(None);
    }
    let Some(group) = first(
        connection,
        "SELECT name FROM groups WHERE groups.id = ?1",
        &[bind(owner)],
    )?
    else {
        return Ok(None);
    };
    let member_ids = all(
        connection,
        "SELECT person_id FROM group_members WHERE group_members.group_id = ?1",
        &[bind(owner)],
    )?
    .iter()
    .map(|row| js(&row[0]))
    .collect();
    Ok(Some(GroupStep {
        name: match js(&group[0]) {
            Value::String(name) => name,
            _ => String::new(),
        },
        member_ids,
    }))
}

/// `judgeOnGroupStep(db, item, personId, act, warnedAbout?)`: the `StepRefusal`, or `None` where
/// the act stands. `act` is `claim`, `takeover` or `change`.
pub fn judge_on_group_step(
    connection: &Connection,
    item: &Value,
    person_id: Option<&str>,
    act: &str,
    warned_about: Option<&str>,
) -> rusqlite::Result<Option<Value>> {
    let assignee = field(item, "assigneeId");
    let refusal = |why: &str, group: &str| -> rusqlite::Result<Option<Value>> {
        Ok(Some(json!({
            "why": why,
            "groupName": group,
            "holder": holder_view(connection, assignee)?,
            "stepId": field(item, "stepId"),
            "pipelineId": field(item, "pipelineId"),
        })))
    };
    let Some(gated) = group_step_of(connection, item)? else {
        return if act == "takeover" {
            refusal("notGroupStep", "")
        } else {
            Ok(None)
        };
    };
    let Some(person_id) = person_id else {
        return refusal("notInGroup", &gated.name);
    };
    let holds = assignee.as_str() == Some(person_id);
    if !gated.member_ids.iter().any(|member| member == person_id) {
        let admin = get_person(connection, person_id)?
            .is_some_and(|person| field(&person, "isAdmin") == true);
        if !(admin && (act == "takeover" || (act == "change" && holds))) {
            return refusal("notInGroup", &gated.name);
        }
    }
    match act {
        "claim" => Ok(None),
        "takeover" => {
            if !assignee.is_null() && assignee.as_str() == warned_about && !holds {
                Ok(None)
            } else {
                refusal("stale", &gated.name)
            }
        }
        _ => {
            if assignee.is_null() {
                refusal("unclaimed", &gated.name)
            } else if holds {
                Ok(None)
            } else {
                refusal("heldBy", &gated.name)
            }
        }
    }
}
