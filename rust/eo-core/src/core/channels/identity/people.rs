//! The organisation's list, as channels (`ipc/identityCommands.ts` over `identity/directory.ts`,
//! `identity/acting.ts`, `record/stepAuthority.ts`, and the people, groups and devices repos):
//! `people:list`, `people:me`, `people:invite`, `people:setAdmin`, `auth:acceptInvitation`,
//! `auth:signIn`, `devices:list`, `devices:revoke`, `groups:save`, `groups:delete`,
//! `steps:setOwner` and `items:authority`.
//!
//! The record owns the list: on a desktop signed in to an organisation every write but
//! `steps:setOwner` goes to the record (`onTheRecord`), and a solo desktop answers from its own
//! tables. `people:list` is the one read that falls back to the local rows when the record cannot
//! be asked.

use std::rc::Rc;

use rusqlite::{Connection, OptionalExtension, Row};
use serde_json::{Map, Value, json};

use super::Identity;
use super::secrets::{
    INVITATION_LIFETIME_MS, hash_password, hash_secret, password_matches, secret_matches,
};
use super::session::ORGANISATION_PEOPLE_KEY;
use crate::core::record::remote_record::RecordTransport;
use crate::core::record::session::client;
use crate::core::repo::settings::{get_setting, set_setting};
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::js_trim;

/// `LOCAL_PERSON_ID` (`packages/core`): the person a solo desktop is.
pub const LOCAL_PERSON_ID: &str = "01a0a0af-6d78-73d8-9954-953391d30f68";

/// `SOMEONE_ELSE` (`packages/core`).
const SOMEONE_ELSE: &str = "someone else";

#[allow(dead_code, unused, clippy::all, clippy::pedantic, clippy::unwrap_used)]
#[path = "../../../../../core-identity-rs/src/port.rs"]
mod gated_identity;

// ── The repos ────────────────────────────────────────────────────────

const PERSON_COLUMNS: &str =
    "id, name, email, created_at, is_admin, invited_at, accepted_at, credential_kind";

/// A `people` row as `toDomain` reads it.
fn person_of(row: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "name": row.get::<_, String>(1)?,
        "email": row.get::<_, Option<String>>(2)?,
        "createdAt": row.get::<_, i64>(3)?,
        "isAdmin": row.get::<_, i64>(4)? != 0,
        "invitedAt": row.get::<_, Option<i64>>(5)?,
        "acceptedAt": row.get::<_, Option<i64>>(6)?,
        "credentialKind": row.get::<_, Option<String>>(7)?,
    }))
}

/// `personView(person)`: a `Person` as the wire carries it.
pub fn person_view(person: &Value) -> Value {
    json!({
        "id": person["id"],
        "name": person["name"],
        "email": person["email"],
        "isAdmin": person["isAdmin"],
        "invitedAt": person["invitedAt"],
        "acceptedAt": person["acceptedAt"],
        "credentialKind": person["credentialKind"],
    })
}

/// `getPerson(db, id)`.
pub fn get_person(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    connection
        .query_row(
            &format!("SELECT {PERSON_COLUMNS} FROM people WHERE people.id = ?1"),
            [id],
            person_of,
        )
        .optional()
}

/// `listPeople(db)`: by when each was made, then id.
pub fn list_people(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {PERSON_COLUMNS} FROM people ORDER BY people.created_at, people.id"
    ))?;
    statement
        .query_map([], person_of)?
        .collect::<rusqlite::Result<Vec<_>>>()
}

/// `normalizeEmail(email)`: trimmed and lower-cased, none where nothing is left.
fn normalize_email(email: &str) -> Option<String> {
    let trimmed = js_trim(email).to_lowercase();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// `findPersonByEmail(db, email)`.
fn find_person_by_email(connection: &Connection, email: &str) -> rusqlite::Result<Option<Value>> {
    let Some(normalised) = normalize_email(email) else {
        return Ok(None);
    };
    connection
        .query_row(
            &format!("SELECT {PERSON_COLUMNS} FROM people WHERE lower(people.email) = ?1"),
            [normalised],
            person_of,
        )
        .optional()
}

/// `createPerson(db, input)`'s row: `fields` in the order the TypeScript writes them.
#[derive(Default)]
struct NewPerson {
    id: Option<String>,
    name: String,
    email: Option<String>,
    is_admin: bool,
    invited_at: Option<i64>,
    accepted_at: Option<i64>,
    credential_kind: Option<String>,
    invite_code_hash: Option<String>,
    invite_expires_at: Option<i64>,
}

/// `createPerson(db, input)`.
fn create_person(store: &Store, input: NewPerson) -> Outcome<Value> {
    let id = input.id.clone().unwrap_or_else(|| store.new_id());
    let now = store.now();
    let email = input.email.as_deref().and_then(normalize_email);
    store.write(|connection| {
        connection.execute(
            "INSERT INTO people (id, name, email, created_at, is_admin, invited_at, accepted_at, credential_kind, \
             password_hash, invite_code_hash, invite_expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10)",
            rusqlite::params![
                id,
                input.name,
                email,
                now,
                i64::from(input.is_admin),
                input.invited_at,
                input.accepted_at,
                input.credential_kind,
                input.invite_code_hash,
                input.invite_expires_at,
            ],
        )?;
        Ok(())
    })?;
    Ok(json!({
        "id": id,
        "name": input.name,
        "email": email,
        "createdAt": now,
        "isAdmin": input.is_admin,
        "invitedAt": input.invited_at,
        "acceptedAt": input.accepted_at,
        "credentialKind": input.credential_kind,
    }))
}

/// `updatePerson(db, id, patch)`: the columns named, as drizzle's `set` writes them.
fn update_person(store: &Store, id: &str, patch: &[(&str, rusqlite::types::Value)]) -> Outcome<()> {
    if patch.is_empty() {
        return Ok(());
    }
    let sets: Vec<String> = patch
        .iter()
        .enumerate()
        .map(|(index, (column, _))| format!("\"{column}\" = ?{}", index + 2))
        .collect();
    let mut values: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Text(id.to_owned())];
    values.extend(patch.iter().map(|(_, value)| value.clone()));
    store.write(|connection| {
        connection.execute(
            &format!("UPDATE people SET {} WHERE people.id = ?1", sets.join(", ")),
            rusqlite::params_from_iter(values),
        )?;
        Ok(())
    })
}

fn sql_text(text: Option<&str>) -> rusqlite::types::Value {
    text.map_or(rusqlite::types::Value::Null, |text| {
        rusqlite::types::Value::Text(text.to_owned())
    })
}

fn sql_int(number: Option<i64>) -> rusqlite::types::Value {
    number.map_or(
        rusqlite::types::Value::Null,
        rusqlite::types::Value::Integer,
    )
}

fn member_ids_of(connection: &Connection, group_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection
        .prepare("SELECT person_id FROM group_members WHERE group_members.group_id = ?1")?;
    statement
        .query_map([group_id], |row| row.get::<_, String>(0))?
        .collect()
}

fn group_view(connection: &Connection, id: String, name: String) -> rusqlite::Result<Value> {
    let members = member_ids_of(connection, &id)?;
    Ok(json!({ "id": id, "name": name, "memberIds": members }))
}

fn groups_where(
    connection: &Connection,
    clause: &str,
    bound: &[&dyn rusqlite::ToSql],
) -> rusqlite::Result<Vec<Value>> {
    let mut statement = connection.prepare(&format!("SELECT id, name FROM groups {clause}"))?;
    let rows = statement
        .query_map(bound, |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, name)| group_view(connection, id, name))
        .collect()
}

/// `listGroups(db)`: by name, case aside.
pub fn list_groups(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    groups_where(connection, "ORDER BY lower(groups.name) ASC", &[])
}

/// `getGroup(db, id)`.
pub fn get_group(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    Ok(groups_where(connection, "WHERE groups.id = ?1", &[&id])?
        .into_iter()
        .next())
}

/// `findGroupByName(db, name)`.
pub(crate) fn find_group_by_name(
    connection: &Connection,
    name: &str,
) -> rusqlite::Result<Option<Value>> {
    let wanted = js_trim(name).to_lowercase();
    Ok(
        groups_where(connection, "WHERE lower(groups.name) = ?1", &[&wanted])?
            .into_iter()
            .next(),
    )
}

/// `saveGroup(db, input)`: the row and its membership in one transaction.
pub(crate) fn save_group(
    store: &Store,
    id: Option<&str>,
    name: &str,
    member_ids: &[String],
) -> Outcome<Value> {
    let id = id.map_or_else(|| store.new_id(), str::to_owned);
    let name = js_trim(name).to_owned();
    let now = store.now();
    let mut members: Vec<&String> = Vec::new();
    for member in member_ids {
        if !members.contains(&member) {
            members.push(member);
        }
    }
    store.write(|connection| {
        connection.execute(
            "INSERT INTO groups (id, name, created_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (id) DO UPDATE SET name = ?2",
            rusqlite::params![id, name, now],
        )?;
        connection.execute(
            "DELETE FROM group_members WHERE group_members.group_id = ?1",
            [&id],
        )?;
        for member in &members {
            connection.execute(
                "INSERT INTO group_members (group_id, person_id) VALUES (?1, ?2)",
                [&id, *member],
            )?;
        }
        Ok(())
    })?;
    store
        .read(|connection| get_group(connection, &id))?
        .ok_or_else(|| {
            Thrown(format!(
                "group {id} vanished between its own write and its read"
            ))
        })
}

const DEVICE_SELECT: &str = "SELECT devices.id, devices.person_id, people.name, devices.name, devices.created_at, \
     devices.last_seen_at, devices.revoked_at FROM devices INNER JOIN people ON people.id = devices.person_id";

fn device_of(row: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "personId": row.get::<_, String>(1)?,
        "personName": row.get::<_, String>(2)?,
        "name": row.get::<_, String>(3)?,
        "createdAt": row.get::<_, i64>(4)?,
        "lastSeenAt": row.get::<_, Option<i64>>(5)?,
        "revokedAt": row.get::<_, Option<i64>>(6)?,
    }))
}

/// `getDevice(db, id)`.
pub(crate) fn get_device(connection: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    connection
        .query_row(
            &format!("{DEVICE_SELECT} WHERE devices.id = ?1"),
            [id],
            device_of,
        )
        .optional()
}

/// `listDevices(db)`: newest first, revoked ones included.
fn list_devices(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    let mut statement =
        connection.prepare(&format!("{DEVICE_SELECT} ORDER BY devices.created_at DESC"))?;
    statement.query_map([], device_of)?.collect()
}

/// `revokeDevice(db, deviceId, at)`.
fn revoke_device(store: &Store, device_id: &str, at: i64) -> Outcome<Option<Value>> {
    store.write(|connection| {
        let revoked: Option<Option<i64>> = connection
            .query_row(
                "SELECT revoked_at FROM devices WHERE devices.id = ?1",
                [device_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(revoked) = revoked else {
            return Ok(None);
        };
        if revoked.is_none() {
            connection.execute(
                "UPDATE devices SET revoked_at = ?2 WHERE devices.id = ?1",
                rusqlite::params![device_id, at],
            )?;
        }
        get_device(connection, device_id)
    })
}

/// `issueDevice(db, input, at)`: the row a sign-in earns, re-issued onto the one this machine
/// held where it is the same person's.
fn issue_device(
    store: &Store,
    person_id: &str,
    name: &str,
    token_hash: &str,
    secrets_key_hash: Option<&str>,
    device_id: Option<&str>,
    at: i64,
) -> Outcome<Value> {
    let existing: Option<String> = match device_id {
        None => None,
        Some(device_id) => store.read(|connection| {
            connection
                .query_row(
                    "SELECT person_id FROM devices WHERE devices.id = ?1",
                    [device_id],
                    |row| row.get(0),
                )
                .optional()
        })?,
    };
    let reuse = device_id.filter(|_| existing.as_deref() == Some(person_id));
    let id = reuse.map_or_else(|| store.new_id(), str::to_owned);
    store.write(|connection| {
        if reuse.is_some() {
            connection.execute(
                "UPDATE devices SET name = ?2, token_hash = ?3, secrets_key_hash = ?4, last_seen_at = ?5, revoked_at = NULL \
                 WHERE devices.id = ?1",
                rusqlite::params![id, name, token_hash, secrets_key_hash, at],
            )?;
        } else {
            connection.execute(
                "INSERT INTO devices (id, person_id, name, token_hash, secrets_key_hash, created_at, last_seen_at, revoked_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, NULL)",
                rusqlite::params![id, person_id, name, token_hash, secrets_key_hash, at],
            )?;
        }
        get_device(connection, &id)
    })?
    .ok_or_else(|| Thrown("device vanished between its own write and its read".to_owned()))
}

// ── Who is asking ────────────────────────────────────────────────────

pub use super::super::checks::Acting;

/// `ActingCaller`.
pub struct Caller {
    pub person: Option<Value>,
    pub admin: bool,
    pub served: bool,
}

/// `actingCaller(db, actingDeviceId)`.
pub fn acting_caller(connection: &Connection, acting: &Acting) -> rusqlite::Result<Caller> {
    Ok(match acting {
        Acting::Absent => {
            let person = get_person(connection, LOCAL_PERSON_ID)?.ok_or_else(|| {
                rusqlite::Error::ToSqlConversionFailure(
                    "no local person row — migration 0077 creates it, so this database has not been migrated".into(),
                )
            })?;
            Caller {
                person: Some(person),
                admin: true,
                served: false,
            }
        }
        Acting::Operator => Caller {
            person: None,
            admin: true,
            served: true,
        },
        Acting::Device(id) => match get_device(connection, id)? {
            None => Caller {
                person: None,
                admin: false,
                served: true,
            },
            Some(device) => {
                let person = get_person(connection, device["personId"].as_str().unwrap_or(""))?;
                let admin = person
                    .as_ref()
                    .is_some_and(|person| person["isAdmin"] == json!(true));
                Caller {
                    person,
                    admin,
                    served: true,
                }
            }
        },
    })
}

/// `signedInPersonId(db)`.
pub fn signed_in_person_id(connection: &Connection) -> rusqlite::Result<String> {
    Ok(
        match get_setting(
            connection,
            crate::core::record::session::PERSON_ID_KEY,
            &json!(""),
        )? {
            Value::String(id) if !id.is_empty() => id,
            _ => LOCAL_PERSON_ID.to_owned(),
        },
    )
}

// ── Asking the record ────────────────────────────────────────────────

/// `context.managed?.client()`: the record this machine is signed in to, or none.
pub(super) fn record_client(identity: &Identity) -> Outcome<Option<Rc<dyn RecordTransport>>> {
    client(&identity.store, &identity.session)
}

/// `onTheRecord(context, channel, payload, refused)`: the record's answer, its refusal in the
/// channel's own shape, or `None` where this installation is the record.
async fn on_the_record(
    identity: &Identity,
    channel: &str,
    payload: Value,
    refused: impl FnOnce(Value) -> Value,
) -> Outcome<Option<Value>> {
    let Some(client) = record_client(identity)? else {
        return Ok(None);
    };
    let answer = client.request(channel, payload).await.map_err(Thrown)?;
    Ok(Some(if answer["ok"] == json!(true) {
        answer["data"].clone()
    } else {
        refused(answer["error"]["message"].clone())
    }))
}

/// `listPeopleCommand(db, context)`.
pub async fn list_people_command(identity: &Identity) -> Outcome<Value> {
    let answer = match record_client(identity)? {
        Some(client) => Some(
            client
                .request("people:list", eo_js::undefined_value())
                .await
                .map_err(Thrown)?,
        ),
        None => None,
    };
    list_people_answered(&identity.store, answer.as_ref())
}

/// `listPeopleCommand(db, context)` once the record this desktop is signed in to has answered
/// `people:list` (`answer`; none where it is signed in to none): the organisation's list, kept
/// for when the network has gone, or this machine's own rows.
pub fn list_people_answered(store: &Store, answer: Option<&Value>) -> Outcome<Value> {
    if let Some(answer) = answer
        && answer["ok"] == json!(true)
    {
        let data = &answer["data"];
        let remembered: Vec<Value> = data["people"]
            .as_array()
            .map(|people| {
                people
                    .iter()
                    .map(|person| json!({ "id": person["id"], "name": person["name"] }))
                    .collect()
            })
            .unwrap_or_default();
        set_setting(store, ORGANISATION_PEOPLE_KEY, &Value::Array(remembered))?;
        return Ok(
            json!({ "people": data["people"], "groups": data["groups"], "fromServer": true }),
        );
    }
    let (people, groups) =
        store.read(|connection| Ok((list_people(connection)?, list_groups(connection)?)))?;
    Ok(json!({
        "people": people.iter().map(person_view).collect::<Vec<_>>(),
        "groups": groups,
        "fromServer": false,
    }))
}

/// `rememberedOrganisationPeople(db)`: the last list the organisation answered with, each entry
/// with a string id and a name that is not empty, the rest skipped.
pub fn remembered_organisation_people(connection: &Connection) -> rusqlite::Result<Vec<Value>> {
    let list = get_setting(connection, ORGANISATION_PEOPLE_KEY, &json!([]))?;
    Ok(list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| match (entry.get("id"), entry.get("name")) {
            (Some(Value::String(id)), Some(Value::String(name))) if !name.is_empty() => {
                Some(json!({ "id": id, "name": name }))
            }
            _ => None,
        })
        .collect())
}

/// `knowAssignee(db, payload, context)` (EO-367): on an item the organisation's record holds, a
/// colleague picked off the organisation's list whom this machine has no row for is written down
/// first (`ensurePerson`), from the list the record answers now or, where it cannot be reached,
/// the last one it answered with. Nothing is written where neither names them: the assignment is
/// then asked of the record under the id alone.
pub async fn know_assignee(
    store: &Store,
    identity: Option<&Identity>,
    item_id: &str,
    person_id: &str,
) -> Outcome<()> {
    if !store.is_replica(Some(item_id)) {
        return Ok(());
    }
    if store
        .read(|connection| get_person(connection, person_id))?
        .is_some()
    {
        return Ok(());
    }
    // `fromTheList`: a solo desktop has no record to ask, and only what the record answered is
    // searched.
    let asking = match identity {
        Some(identity) if record_client(identity)?.is_some() => Some(identity),
        _ => None,
    };
    let known = if let Some(identity) = asking {
        let list = list_people_command(identity).await?;
        if list["fromServer"] == json!(true) {
            list["people"].as_array().and_then(|people| {
                people
                    .iter()
                    .find(|person| person["id"].as_str() == Some(person_id))
                    .cloned()
            })
        } else {
            None
        }
    } else {
        None
    };
    let found = match known {
        Some(found) => Some(found),
        // `rememberedOrganisationPerson(db, personId)`.
        None => store.read(|connection| {
            Ok(remembered_organisation_people(connection)?
                .into_iter()
                .find(|person| person["id"].as_str() == Some(person_id)))
        })?,
    };
    if let Some(found) = found {
        let now = store.now();
        store.write(|connection| {
            crate::core::record::replica::ensure_person(
                connection,
                &found["id"],
                &found["name"],
                now,
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

/// `whoAmICommand(db, payload)`.
pub fn who_am_i(store: &Store, acting: &Acting) -> Outcome<Value> {
    let caller = store.read(|connection| acting_caller(connection, acting))?;
    Ok(json!({
        "person": caller.person.as_ref().map_or(Value::Null, person_view),
        "admin": caller.admin,
        "organisation": caller.served,
    }))
}

/// `people:invite`'s payload, as zod parsed it.
pub struct Invite {
    pub email: String,
    pub name: Option<String>,
    pub is_admin: bool,
}

impl Invite {
    fn payload(&self) -> Value {
        let mut payload = Map::new();
        payload.insert("email".into(), json!(self.email));
        if let Some(name) = &self.name {
            payload.insert("name".into(), json!(name));
        }
        payload.insert("isAdmin".into(), json!(self.is_admin));
        Value::Object(payload)
    }
}

/// `invitePersonCommand(db, payload, context)` over `invitePerson(db, input)`.
pub async fn invite(identity: &Identity, input: Invite) -> Outcome<Value> {
    let refusal = |problem: Value| json!({ "person": null, "invitePath": null, "expiresAt": null, "problem": problem });
    if let Some(answer) = on_the_record(identity, "people:invite", input.payload(), refusal).await?
    {
        return Ok(answer);
    }
    let store = &identity.store;
    let Some(email) = normalize_email(&input.email) else {
        return Ok(refusal(json!(
            "An invitation needs an email address to go to."
        )));
    };
    if !email.contains('@') {
        return Ok(refusal(json!(format!(
            "\"{}\" is not an email address.",
            js_trim(&input.email)
        ))));
    }
    let code = (identity.mint)();
    let at = store.now();
    let expires_at = at + INVITATION_LIFETIME_MS;
    let existing = store.read(|connection| find_person_by_email(connection, &email))?;
    let person = match existing {
        Some(existing) => {
            if !existing["acceptedAt"].is_null() {
                return Ok(refusal(json!(format!(
                    "{email} is already on this organisation's list and has accepted their invitation."
                ))));
            }
            let id = existing["id"].as_str().unwrap_or_default().to_owned();
            let mut patch: Vec<(&str, rusqlite::types::Value)> = Vec::new();
            if let Some(name) = input
                .name
                .as_deref()
                .map(js_trim)
                .filter(|name| !name.is_empty())
            {
                patch.push(("name", sql_text(Some(name))));
            }
            patch.push(("is_admin", sql_int(Some(i64::from(input.is_admin)))));
            patch.push(("invited_at", sql_int(Some(at))));
            patch.push(("invite_code_hash", sql_text(Some(&hash_secret(&code)))));
            patch.push(("invite_expires_at", sql_int(Some(expires_at))));
            update_person(store, &id, &patch)?;
            store
                .read(|connection| get_person(connection, &id))?
                .ok_or_else(|| {
                    Thrown(format!(
                        "person {id} vanished between its own write and its read"
                    ))
                })?
        }
        None => {
            let name = input
                .name
                .as_deref()
                .map(js_trim)
                .filter(|name| !name.is_empty())
                .map_or_else(
                    || email.split('@').next().unwrap_or(&email).to_owned(),
                    str::to_owned,
                );
            create_person(
                store,
                NewPerson {
                    name,
                    email: Some(email.clone()),
                    is_admin: input.is_admin,
                    invited_at: Some(at),
                    invite_code_hash: Some(hash_secret(&code)),
                    invite_expires_at: Some(expires_at),
                    ..NewPerson::default()
                },
            )?
        }
    };
    Ok(json!({
        "person": person_view(&person),
        "invitePath": gated_identity::invitation_path(code).map_err(Thrown)?,
        "expiresAt": expires_at,
        "problem": null,
    }))
}

/// `setAdminCommand(db, payload, context)`, then the handler's `config:changed` when it worked.
pub async fn set_admin(identity: &Identity, person_id: String, is_admin: bool) -> Outcome<Value> {
    let answer = set_admin_answer(identity, person_id, is_admin).await?;
    if answer["problem"].is_null() {
        identity.store.push("config:changed", json!({}));
    }
    Ok(answer)
}

async fn set_admin_answer(
    identity: &Identity,
    person_id: String,
    is_admin: bool,
) -> Outcome<Value> {
    let payload = json!({ "personId": person_id, "isAdmin": is_admin });
    let refusal = |problem: Value| json!({ "person": null, "problem": problem });
    if let Some(answer) = on_the_record(identity, "people:setAdmin", payload, refusal).await? {
        return Ok(answer);
    }
    let store = &identity.store;
    let Some(person) = store.read(|connection| get_person(connection, &person_id))? else {
        return Ok(refusal(json!("That person is not on this server's list.")));
    };
    if !is_admin && person["isAdmin"] == json!(true) {
        let others = store
            .read(list_people)?
            .into_iter()
            .filter(|candidate| {
                candidate["isAdmin"] == json!(true) && candidate["id"] != person["id"]
            })
            .count();
        if others == 0 {
            return Ok(json!({
                "person": person_view(&person),
                "problem": "This is the only administrator left. Make somebody else an administrator first.",
            }));
        }
    }
    update_person(
        store,
        &person_id,
        &[("is_admin", sql_int(Some(i64::from(is_admin))))],
    )?;
    let updated = store.read(|connection| get_person(connection, &person_id))?;
    Ok(json!({ "person": updated.as_ref().map_or(Value::Null, person_view), "problem": null }))
}

/// `auth:acceptInvitation`'s payload.
pub struct Accept {
    pub code: String,
    pub password: String,
    pub name: Option<String>,
}

/// `acceptInvitationCommand(db, payload)` over `acceptInvitation(db, request)`.
pub fn accept_invitation(identity: &Identity, request: &Accept) -> Outcome<Value> {
    let store = &identity.store;
    let unusable = json!({
        "accepted": null,
        "problem": "That invitation link is not one this server is waiting for. Ask your admin to send a new one.",
    });
    let at = store.now();
    // `pendingInvitations(db)`, in the table's own order.
    let pending: Vec<(Value, String, Option<i64>)> = store.read(|connection| {
        let mut statement = connection.prepare(&format!(
            "SELECT {PERSON_COLUMNS}, invite_code_hash, invite_expires_at FROM people \
             WHERE invite_code_hash IS NOT NULL AND accepted_at IS NULL"
        ))?;
        statement
            .query_map([], |row| {
                Ok((
                    person_of(row)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, Option<i64>>(9)?,
                ))
            })?
            .collect()
    })?;
    let Some((person, _, expires)) = pending
        .into_iter()
        .find(|(_, hash, _)| secret_matches(&request.code, Some(hash)))
    else {
        return Ok(unusable);
    };
    if expires.is_some_and(|expires| expires <= at) {
        return Ok(unusable);
    }
    let Some(email) = person["email"].as_str().map(str::to_owned) else {
        return Ok(unusable);
    };
    let id = person["id"].as_str().unwrap_or_default().to_owned();
    let mut patch: Vec<(&str, rusqlite::types::Value)> = Vec::new();
    if let Some(name) = request
        .name
        .as_deref()
        .map(js_trim)
        .filter(|name| !name.is_empty())
    {
        patch.push(("name", sql_text(Some(name))));
    }
    patch.push(("accepted_at", sql_int(Some(at))));
    patch.push(("credential_kind", sql_text(Some("password"))));
    patch.push((
        "password_hash",
        sql_text(Some(&hash_password(&request.password, &(identity.salt)()))),
    ));
    patch.push(("invite_code_hash", rusqlite::types::Value::Null));
    patch.push(("invite_expires_at", rusqlite::types::Value::Null));
    update_person(store, &id, &patch)?;
    let accepted = store
        .read(|connection| get_person(connection, &id))?
        .ok_or_else(|| {
            Thrown(format!(
                "person {id} vanished between its own write and its read"
            ))
        })?;
    Ok(json!({
        "accepted": { "personId": accepted["id"], "name": accepted["name"], "email": email, "credentialKind": "password" },
        "problem": null,
    }))
}

/// `auth:signIn`'s payload, as `SignInRequestSchema` parsed it.
pub struct ServerSignIn {
    pub email: String,
    pub password: String,
    pub device_name: String,
    pub device_id: Option<String>,
    pub runs_work: bool,
}

/// `signInCommand(db, payload)` over `signIn(db, request)`: a device token, and the
/// organisation-secrets key where the device runs work.
pub fn server_sign_in(identity: &Identity, request: &ServerSignIn) -> Outcome<Value> {
    let store = &identity.store;
    let refused = json!({
        "session": null,
        "problem": "That email address and password do not match anybody on this server.",
    });
    let at = store.now();
    let person = store.read(|connection| find_person_by_email(connection, &request.email))?;
    let stored = match &person {
        None => None,
        Some(person) => store.read(|connection| {
            connection
                .query_row(
                    "SELECT password_hash FROM people WHERE people.id = ?1",
                    [person["id"].as_str().unwrap_or_default()],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
        })?,
    };
    // `decoyHash()`: one hash, made the first time it is wanted, so a wrong address costs
    // scrypt's time as a wrong password does.
    let against = stored.flatten().unwrap_or_else(decoy_hash);
    let matched = password_matches(&request.password, Some(&against));
    let Some(person) = person.filter(|_| matched) else {
        return Ok(refused);
    };
    if person["acceptedAt"].is_null() {
        return Ok(json!({
            "session": null,
            "problem": "That invitation has not been accepted yet. Open the link your admin sent you first.",
        }));
    }
    let token = (identity.mint)();
    let secrets_key = request.runs_work.then(|| (identity.mint)());
    let device = issue_device(
        store,
        person["id"].as_str().unwrap_or_default(),
        js_trim(&request.device_name),
        &hash_secret(&token),
        secrets_key.as_deref().map(hash_secret).as_deref(),
        request.device_id.as_deref(),
        at,
    )?;
    Ok(json!({
        "session": {
            "token": token,
            "secretsKey": secrets_key,
            "deviceId": device["id"],
            "person": person_view(&person),
        },
        "problem": null,
    }))
}

/// `decoyHash()`.
fn decoy_hash() -> String {
    static DECOY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DECOY
        .get_or_init(|| {
            hash_password(
                &super::secrets::mint_secret(),
                &super::secrets::random_bytes(16),
            )
        })
        .clone()
}

/// `listDevicesCommand(db, context)`.
pub async fn list_devices_command(identity: &Identity) -> Outcome<Value> {
    let refusal = |problem: Value| json!({ "devices": [], "problem": problem });
    if let Some(answer) =
        on_the_record(identity, "devices:list", eo_js::undefined_value(), refusal).await?
    {
        return Ok(answer);
    }
    let devices = identity.store.read(list_devices)?;
    Ok(json!({ "devices": devices, "problem": null }))
}

/// `revokeDeviceCommand(db, payload, context)`.
pub async fn revoke_device_command(identity: &Identity, device_id: String) -> Outcome<Value> {
    let refusal = |problem: Value| json!({ "device": null, "problem": problem });
    let payload = json!({ "deviceId": device_id });
    if let Some(answer) = on_the_record(identity, "devices:revoke", payload, refusal).await? {
        return Ok(answer);
    }
    let at = identity.store.now();
    Ok(match revoke_device(&identity.store, &device_id, at)? {
        None => refusal(json!("There is no such device on this server.")),
        Some(device) => json!({ "device": device, "problem": null }),
    })
}

/// `groups:save`'s payload.
pub struct SaveGroup {
    pub id: Option<String>,
    pub name: String,
    pub member_ids: Vec<String>,
}

/// `saveGroupCommand(db, payload, context)`, then the handler's `config:changed` when it worked.
pub async fn save_group_command(identity: &Identity, input: SaveGroup) -> Outcome<Value> {
    let answer = save_group_answer(identity, input).await?;
    if answer["problem"].is_null() {
        identity.store.push("config:changed", json!({}));
    }
    Ok(answer)
}

async fn save_group_answer(identity: &Identity, input: SaveGroup) -> Outcome<Value> {
    let refusal = |problem: Value| json!({ "group": null, "problem": problem });
    let mut payload = Map::new();
    if let Some(id) = &input.id {
        payload.insert("id".into(), json!(id));
    }
    payload.insert("name".into(), json!(input.name));
    payload.insert("memberIds".into(), json!(input.member_ids));
    if let Some(answer) =
        on_the_record(identity, "groups:save", Value::Object(payload), refusal).await?
    {
        return Ok(answer);
    }
    let store = &identity.store;
    let name = js_trim(&input.name);
    if name.is_empty() {
        return Ok(refusal(json!(
            "A group needs a name — it is what a column head shows."
        )));
    }
    if let Some(clash) = store.read(|connection| find_group_by_name(connection, name))?
        && clash["id"].as_str() != input.id.as_deref()
    {
        return Ok(refusal(json!(format!(
            "There is already a group called \"{}\".",
            clash["name"].as_str().unwrap_or_default()
        ))));
    }
    let unknown = store.read(|connection| {
        for id in &input.member_ids {
            if get_person(connection, id)?.is_none() {
                return Ok(true);
            }
        }
        Ok(false)
    })?;
    if unknown {
        return Ok(refusal(json!(
            "That group names somebody who is not on this list."
        )));
    }
    let group = save_group(store, input.id.as_deref(), name, &input.member_ids)?;
    Ok(json!({ "group": group, "problem": null }))
}

/// `deleteGroupCommand(db, payload, context)`, then the handler's `config:changed` when it
/// deleted.
pub async fn delete_group_command(identity: &Identity, group_id: String) -> Outcome<Value> {
    let answer = delete_group_answer(identity, group_id).await?;
    if answer["deleted"] == json!(true) {
        identity.store.push("config:changed", json!({}));
    }
    Ok(answer)
}

async fn delete_group_answer(identity: &Identity, group_id: String) -> Outcome<Value> {
    let refusal = |problem: Value| json!({ "deleted": false, "problem": problem });
    let payload = json!({ "groupId": group_id });
    if let Some(answer) = on_the_record(identity, "groups:delete", payload, refusal).await? {
        return Ok(answer);
    }
    let store = &identity.store;
    if store
        .read(|connection| get_group(connection, &group_id))?
        .is_none()
    {
        return Ok(refusal(json!("There is no such group.")));
    }
    store.write(|connection| {
        connection.execute(
            "UPDATE pipeline_steps SET owner_group_id = NULL WHERE pipeline_steps.owner_group_id = ?1",
            [&group_id],
        )?;
        connection.execute("DELETE FROM groups WHERE groups.id = ?1", [&group_id])?;
        Ok(())
    })?;
    Ok(json!({ "deleted": true, "problem": null }))
}

/// What a person is told when the name they picked is on a list this machine could not fetch.
const UNREACHABLE: &str = "EO could not reach your organisation just now, so it cannot say who that is. Try again in a moment.";

/// `fromTheList(db, context, pick)`: whether the record answered, and what it held.
async fn from_the_list(identity: &Identity) -> Outcome<(bool, Option<Value>)> {
    if record_client(identity)?.is_none() {
        return Ok((true, None));
    }
    let list = list_people_command(identity).await?;
    Ok(if list["fromServer"] == json!(true) {
        (true, Some(list))
    } else {
        (false, None)
    })
}

fn find_in(list: Option<&Value>, key: &str, id: &str) -> Option<Value> {
    list?[key]
        .as_array()?
        .iter()
        .find(|entry| entry["id"].as_str() == Some(id))
        .cloned()
}

/// `adoptPerson(db, person)`: the id the step will point its foreign key at.
fn adopt_person(store: &Store, person: &Value) -> Outcome<String> {
    if let Some(email) = person["email"].as_str()
        && let Some(seen) = store.read(|connection| find_person_by_email(connection, email))?
    {
        return Ok(seen["id"].as_str().unwrap_or_default().to_owned());
    }
    let created = create_person(
        store,
        NewPerson {
            id: person["id"].as_str().map(str::to_owned),
            name: person["name"].as_str().unwrap_or_default().to_owned(),
            email: person["email"].as_str().map(str::to_owned),
            is_admin: person["isAdmin"] == json!(true),
            invited_at: person["invitedAt"].as_i64(),
            accepted_at: person["acceptedAt"].as_i64(),
            credential_kind: person["credentialKind"].as_str().map(str::to_owned),
            ..NewPerson::default()
        },
    )?;
    Ok(created["id"].as_str().unwrap_or_default().to_owned())
}

/// `steps:setOwner`'s payload.
pub struct StepOwner {
    pub step_id: String,
    pub person_id: Option<String>,
    pub group_id: Option<String>,
}

/// `setStepOwnerCommand(db, payload, context)`, then the handler's `config:changed` when it
/// worked.
pub async fn set_step_owner(identity: &Identity, input: StepOwner) -> Outcome<Value> {
    let answer = set_step_owner_answer(identity, input).await?;
    if answer["problem"].is_null() {
        identity.store.push("config:changed", json!({}));
    }
    Ok(answer)
}

async fn set_step_owner_answer(identity: &Identity, input: StepOwner) -> Outcome<Value> {
    let problem = |text: String| Ok(json!({ "problem": text }));
    if input.person_id.is_some() && input.group_id.is_some() {
        return problem("A step waits on a person or on a group, not on both.".into());
    }
    let store = &identity.store;
    let Some(step) = store
        .read(|connection| crate::core::repo::pipelines::get_step(connection, &input.step_id))?
    else {
        return problem("That step is not in this pipeline any more.".into());
    };
    if step["type"] != json!("user") {
        return problem(format!(
            "\"{}\" is not a step a person waits at, so nobody waits on it.",
            step["name"].as_str().unwrap_or_default()
        ));
    }
    // `adopt(db, context, payload)`.
    let mut person_id = input.person_id.clone();
    if let Some(id) = &input.person_id
        && store
            .read(|connection| get_person(connection, id))?
            .is_none()
    {
        let (asked, list) = from_the_list(identity).await?;
        if !asked {
            return problem(UNREACHABLE.into());
        }
        let Some(found) = find_in(list.as_ref(), "people", id) else {
            return problem("That person is not on this list.".into());
        };
        person_id = Some(adopt_person(store, &found)?);
    }
    if let Some(id) = &input.group_id
        && store
            .read(|connection| get_group(connection, id))?
            .is_none()
    {
        let (asked, list) = from_the_list(identity).await?;
        if !asked {
            return problem(UNREACHABLE.into());
        }
        let Some(found) = find_in(list.as_ref(), "groups", id) else {
            return problem("That group is not on this list.".into());
        };
        let name = found["name"].as_str().unwrap_or_default();
        if let Some(clash) = store.read(|connection| find_group_by_name(connection, name))?
            && clash["id"] != found["id"]
        {
            return problem(format!(
                "This machine already has its own group called \"{name}\". Rename or delete it before using your organisation's."
            ));
        }
        save_group(store, Some(id), name, &[])?;
    }
    store.write(|connection| {
        connection.execute(
            "UPDATE pipeline_steps SET owner_person_id = ?2, owner_group_id = ?3 WHERE pipeline_steps.id = ?1",
            rusqlite::params![input.step_id, person_id, input.group_id],
        )?;
        Ok(())
    })?;
    Ok(json!({ "problem": null }))
}

/// `holderView(db, assigneeId)`.
fn holder_view(connection: &Connection, assignee_id: &Value) -> rusqlite::Result<Value> {
    let Some(id) = assignee_id.as_str() else {
        return Ok(Value::Null);
    };
    let name = get_person(connection, id)?
        .and_then(|person| person["name"].as_str().map(str::to_owned))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| SOMEONE_ELSE.to_owned());
    Ok(json!({ "id": id, "name": name }))
}

/// `authorityFor(db, item, personId)`.
fn authority_for(
    connection: &Connection,
    item: &Value,
    person_id: Option<&str>,
) -> rusqlite::Result<Value> {
    let Some(step) = crate::core::repo::versions::step_for_item(connection, item)? else {
        return Ok(Value::Null);
    };
    let Some(group_id) = step["ownerGroupId"]
        .as_str()
        .filter(|_| step["type"] == json!("user"))
    else {
        return Ok(Value::Null);
    };
    let Some(group) = get_group(connection, group_id)? else {
        return Ok(Value::Null);
    };
    let view = json!({ "id": group["id"], "name": group["name"] });
    let holder = holder_view(connection, &item["assigneeId"])?;
    let member = |id: &str| {
        group["memberIds"]
            .as_array()
            .is_some_and(|members| members.iter().any(|member| member.as_str() == Some(id)))
    };
    let held_by = |id: &str| item["assigneeId"].as_str() == Some(id);
    if let Some(id) = person_id
        && member(id)
    {
        return Ok(
            json!({ "group": view, "holder": holder, "you": if held_by(id) { "holder" } else { "member" } }),
        );
    }
    if let Some(id) = person_id
        && get_person(connection, id)?.is_some_and(|person| person["isAdmin"] == json!(true))
        && !holder.is_null()
    {
        let you = if holder["id"].as_str() == Some(id) {
            "holder"
        } else {
            "member"
        };
        return Ok(json!({ "group": view, "holder": holder, "you": you }));
    }
    Ok(json!({ "group": view, "holder": holder, "you": "outsider" }))
}

/// `itemAuthorityCommand(db, payload, context)`.
pub async fn item_authority(
    identity: &Identity,
    item_id: String,
    acting: Acting,
) -> Outcome<Value> {
    let store = &identity.store;
    let Some(item) =
        store.read(|connection| crate::core::store::items::get_item(connection, &item_id))?
    else {
        return Ok(json!({ "authority": null }));
    };
    if !store.is_replica(Some(&item_id)) {
        return store.read(|connection| {
            let caller = acting_caller(connection, &acting)?;
            if !caller.served {
                return Ok(json!({ "authority": null }));
            }
            let person = caller
                .person
                .as_ref()
                .and_then(|person| person["id"].as_str());
            Ok(json!({ "authority": authority_for(connection, &item, person)? }))
        });
    }
    let mut group: Option<Value> = None;
    let mut outsider = false;
    if let Some(client) = record_client(identity)? {
        let answer = client
            .request("items:authority", json!({ "itemId": item_id }))
            .await
            .map_err(Thrown)?;
        if answer["ok"] == json!(true) {
            let authority = &answer["data"]["authority"];
            if authority.is_null() {
                return Ok(json!({ "authority": null }));
            }
            group = Some(authority["group"].clone());
            outsider = authority["you"] == json!("outsider");
        }
    }
    store.read(|connection| {
        let you = signed_in_person_id(connection)?;
        let group = match group {
            Some(group) => group,
            None => {
                let Some(step) = crate::core::repo::versions::step_for_item(connection, &item)?
                else {
                    return Ok(json!({ "authority": null }));
                };
                let Some(group_id) = step["ownerGroupId"]
                    .as_str()
                    .filter(|_| step["type"] == json!("user"))
                else {
                    return Ok(json!({ "authority": null }));
                };
                let local = get_group(connection, group_id)?;
                outsider = local.as_ref().is_some_and(|local| {
                    !local["memberIds"].as_array().is_some_and(|members| {
                        members.iter().any(|member| member.as_str() == Some(&you))
                    })
                });
                let name = local
                    .as_ref()
                    .and_then(|local| local["name"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| "its group".to_owned());
                json!({ "id": group_id, "name": name })
            }
        };
        let holder = holder_view(connection, &item["assigneeId"])?;
        let you = if outsider {
            "outsider"
        } else if holder["id"].as_str() == Some(&you) {
            "holder"
        } else {
            "member"
        };
        Ok(json!({ "authority": { "group": group, "holder": holder, "you": you } }))
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::{ORGANISATION_PEOPLE_KEY, get_person, know_assignee};
    use crate::core::store::{Recorder, Store};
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

    /// A store over `people` and `app_settings`, where `held` is the one item the organisation's
    /// record holds and the last list it answered with names Erin.
    fn store() -> Store {
        let connection = rusqlite::Connection::open_in_memory().expect("a database");
        connection
            .execute_batch(
                "CREATE TABLE people (id TEXT PRIMARY KEY, name TEXT NOT NULL, email TEXT, created_at INTEGER NOT NULL,
                   is_admin INTEGER NOT NULL DEFAULT 0, invited_at INTEGER, accepted_at INTEGER, credential_kind TEXT,
                   password_hash TEXT, invite_code_hash TEXT, invite_expires_at INTEGER);
                 CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);",
            )
            .expect("the tables");
        connection
            .execute(
                "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, 1)",
                rusqlite::params![
                    ORGANISATION_PEOPLE_KEY,
                    json!([{ "id": "erin", "name": "Erin" }, { "id": "nameless", "name": "" }])
                        .to_string()
                ],
            )
            .expect("the remembered list");
        let writer = Writer::from_connection(
            connection,
            Arc::new(crate::core::ManualClock::new(7)),
            Arc::new(Nowhere),
        )
        .expect("a writer");
        Store::new(Arc::new(writer), Rc::new(Recorder::default()))
            .with_replicas(Rc::new(|item: Option<&str>| item == Some("held")))
    }

    fn named(store: &Store, id: &str) -> Option<Value> {
        store
            .read(|connection| get_person(connection, id))
            .expect("a read")
    }

    fn know(store: &Store, item: &str, person: &str) {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
            .block_on(know_assignee(store, None, item, person))
            .expect("known");
    }

    #[test]
    fn a_colleague_off_the_last_list_is_written_down_before_a_replica_is_assigned() {
        let store = store();
        know(&store, "held", "erin");
        let erin = named(&store, "erin").expect("Erin's row");
        assert_eq!(erin["name"], "Erin");
        assert_eq!(erin["createdAt"], 7);
        // Nobody the list names, and an entry with no name, are left for the record to name.
        know(&store, "held", "zed");
        know(&store, "held", "nameless");
        assert!(named(&store, "zed").is_none());
        assert!(named(&store, "nameless").is_none());
    }

    #[test]
    fn an_item_this_machine_holds_itself_adopts_nobody() {
        let store = store();
        know(&store, "mine", "erin");
        assert!(named(&store, "erin").is_none());
    }
}
