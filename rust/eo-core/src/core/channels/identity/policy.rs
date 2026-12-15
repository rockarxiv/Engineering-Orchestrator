//! The organisation's policy, as channels (`ipc/policyCommands.ts` over `policy/policy.ts` and
//! `policy/organisationSecrets.ts`): `policy:get`, `policy:save`, `policy:setSecret` and
//! `policy:clearSecret`.
//!
//! The rule is the identity channels' one: a desktop signed in to an organisation forwards each
//! write to its record, and a solo desktop answers from its own `policy.published` row and its own
//! `organisation-secrets` directory.

use serde_json::{Map, Value, json};

use super::Identity;
use super::people::{Acting, acting_caller, signed_in_person_id};
use crate::core::record::policy::read_policy;
use crate::core::record::session::POLICY_KEY;
use crate::core::repo::settings::set_setting;
use crate::core::store::{Outcome, Thrown};
use crate::core::supervisor::budgets::{
    person_budget_across, person_cost_cents_since, start_of_day,
};

/// The payload as zod parsed it, `actingDeviceId` back where the door stamped it.
fn with_acting(acting: &Acting, mut fields: Map<String, Value>) -> Value {
    let mut payload = Map::new();
    match acting {
        Acting::Absent => {}
        Acting::Operator => {
            payload.insert("actingDeviceId".into(), Value::Null);
        }
        Acting::Device(id) => {
            payload.insert("actingDeviceId".into(), json!(id));
        }
    }
    payload.append(&mut fields);
    Value::Object(payload)
}

/// `whoIsAsking(db, actingDeviceId)`: this machine's signed-in person on its own window, or the
/// person behind the device the door named.
fn who_is_asking(identity: &Identity, acting: &Acting) -> Outcome<Option<String>> {
    identity.store.read(|connection| {
        Ok(match acting {
            Acting::Absent => Some(signed_in_person_id(connection)?),
            _ => acting_caller(connection, acting)?
                .person
                .and_then(|person| person["id"].as_str().map(str::to_owned)),
        })
    })
}

/// `personBudgetFor(db, policy, personId)`.
fn person_budget_for(
    identity: &Identity,
    policy: &Value,
    person: Option<&str>,
) -> Outcome<Option<(f64, f64)>> {
    let (Some(budget), Some(person)) = (policy["perPersonDailyBudgetCents"].as_f64(), person)
    else {
        return Ok(None);
    };
    let since = start_of_day(identity.store.now());
    Ok(Some((
        person_cost_cents_since(&identity.store, person, since)?,
        budget,
    )))
}

/// `getPolicyCommand(db, context, payload)`.
pub async fn get(identity: &Identity, acting: Acting) -> Outcome<Value> {
    let client = super::people::record_client(identity)?;
    let from_record = match &client {
        None => None,
        Some(client) => Some(
            client
                .request("policy:get", with_acting(&acting, Map::new()))
                .await
                .map_err(Thrown)?,
        ),
    };
    let answered = from_record
        .as_ref()
        .filter(|answer| answer["ok"] == json!(true))
        .map(|answer| &answer["data"]);
    let policy = match answered {
        Some(data) => data["policy"].clone(),
        None => read_policy(&identity.store)?,
    };
    let on_the_record = answered
        .map(|data| &data["yours"])
        .filter(|yours| !yours.is_null());
    let asking = who_is_asking(identity, &acting)?;
    let here = person_budget_for(identity, &policy, asking.as_deref())?;
    let budget_cents = here
        .map(|(_, budget)| budget)
        .or_else(|| on_the_record.and_then(|yours| yours["budgetCents"].as_f64()));
    let caller = identity
        .store
        .read(|connection| acting_caller(connection, &acting))?;
    let yours = match budget_cents {
        None => Value::Null,
        Some(budget) => person_budget_across(
            budget,
            &[
                on_the_record
                    .and_then(|yours| yours["spentCents"].as_f64())
                    .unwrap_or(0.0),
                here.map_or(0.0, |(spent, _)| spent),
            ],
        ),
    };
    Ok(json!({
        "policy": policy,
        "fromServer": answered.is_some(),
        "mayPublish": client.is_none() && caller.served && caller.admin,
        "yours": yours,
    }))
}

/// `policy:save`'s payload, as zod parsed it.
pub struct Save {
    pub acting: Acting,
    pub allowed_backends: Value,
    pub budget_cents: Value,
    pub mcp_servers: Vec<Value>,
}

/// `savePolicyCommand(db, context, input)`, then the handler's `config:changed` when it saved.
pub async fn save(identity: &Identity, input: Save) -> Outcome<Value> {
    let answer = save_answer(identity, input).await?;
    if answer["saved"] == json!(true) {
        identity.store.push("config:changed", json!({}));
    }
    Ok(answer)
}

async fn save_answer(identity: &Identity, input: Save) -> Outcome<Value> {
    if let Some(client) = super::people::record_client(identity)? {
        let mut fields = Map::new();
        fields.insert("allowedBackends".into(), input.allowed_backends.clone());
        fields.insert(
            "perPersonDailyBudgetCents".into(),
            input.budget_cents.clone(),
        );
        fields.insert("mcpServers".into(), Value::Array(input.mcp_servers.clone()));
        let answer = client
            .request("policy:save", with_acting(&input.acting, fields))
            .await
            .map_err(Thrown)?;
        return Ok(if answer["ok"] == json!(true) {
            answer["data"].clone()
        } else {
            json!({
                "saved": false,
                "policy": read_policy(&identity.store)?,
                "problem": answer["error"]["message"],
            })
        });
    }
    let names = crate::core::providers::secrets::list_organisation_secret_names(
        identity.session.secrets(),
    )?;
    let by = who_is_asking(identity, &input.acting)?;
    let policy = json!({
        "allowedBackends": input.allowed_backends,
        "perPersonDailyBudgetCents": input.budget_cents,
        "mcpServers": input.mcp_servers,
        "secretNames": names,
        "publishedAt": identity.store.now(),
        "publishedBy": by,
    });
    set_setting(&identity.store, POLICY_KEY, &policy)?;
    Ok(json!({ "saved": true, "policy": policy, "problem": null }))
}

/// `policy:setSecret`'s and `policy:clearSecret`'s payload.
pub struct Secret {
    pub acting: Acting,
    pub name: String,
    pub value: Option<String>,
}

impl Secret {
    fn payload(&self) -> Value {
        let mut fields = Map::new();
        fields.insert("name".into(), json!(self.name));
        if let Some(value) = &self.value {
            fields.insert("value".into(), json!(value));
        }
        with_acting(&self.acting, fields)
    }
}

/// `setPolicySecretCommand(db, context, input)`, then the handler's `config:changed` when it
/// saved.
pub async fn set_secret(identity: &Identity, input: Secret) -> Outcome<Value> {
    let answer = set_secret_answer(identity, &input).await?;
    if answer["saved"] == json!(true) {
        identity.store.push("config:changed", json!({}));
    }
    Ok(answer)
}

async fn set_secret_answer(identity: &Identity, input: &Secret) -> Outcome<Value> {
    if let Some(client) = super::people::record_client(identity)? {
        let answer = client
            .request("policy:setSecret", input.payload())
            .await
            .map_err(Thrown)?;
        return Ok(if answer["ok"] == json!(true) {
            answer["data"].clone()
        } else {
            json!({ "saved": false, "problem": answer["error"]["message"] })
        });
    }
    let value = input.value.as_deref().unwrap_or_default();
    if let Err(reason) = crate::core::providers::secrets::store_organisation_secret(
        identity.session.secrets(),
        &input.name,
        value,
    )? {
        return Ok(json!({ "saved": false, "problem": reason }));
    }
    let by = who_is_asking(identity, &input.acting)?;
    republish_names(identity, by)?;
    Ok(json!({ "saved": true, "problem": null }))
}

/// `clearPolicySecretCommand(db, context, input)`, then the handler's `config:changed` when it
/// cleared.
pub async fn clear_secret(identity: &Identity, input: Secret) -> Outcome<Value> {
    let answer = clear_secret_answer(identity, &input).await?;
    if answer["cleared"] == json!(true) {
        identity.store.push("config:changed", json!({}));
    }
    Ok(answer)
}

async fn clear_secret_answer(identity: &Identity, input: &Secret) -> Outcome<Value> {
    if let Some(client) = super::people::record_client(identity)? {
        let answer = client
            .request("policy:clearSecret", input.payload())
            .await
            .map_err(Thrown)?;
        return Ok(if answer["ok"] == json!(true) {
            answer["data"].clone()
        } else {
            json!({ "cleared": false, "problem": answer["error"]["message"] })
        });
    }
    crate::core::providers::secrets::clear_organisation_secret(
        identity.session.secrets(),
        &input.name,
    )?;
    let by = who_is_asking(identity, &input.acting)?;
    republish_names(identity, by)?;
    Ok(json!({ "cleared": true, "problem": null }))
}

/// `republishNames(db, context, by)`: the policy as it stood, its secret names as they now are.
fn republish_names(identity: &Identity, by: Option<String>) -> Outcome<()> {
    let mut policy = read_policy(&identity.store)?;
    policy["secretNames"] = json!(
        crate::core::providers::secrets::list_organisation_secret_names(
            identity.session.secrets()
        )?
    );
    policy["publishedAt"] = json!(identity.store.now());
    policy["publishedBy"] = json!(by);
    set_setting(&identity.store, POLICY_KEY, &policy)
}
