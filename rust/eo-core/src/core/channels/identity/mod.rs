//! W8 C1 (rust/W8.md): identity, session and policy, answered on the core's actor once it owns
//! `core`.
//!
//! - [`session`]: this machine's sign-in (`ipc/sessionCommands.ts`, `managed/session.ts`'s
//!   writers) and its link to its record (`record/syncStatus.ts`): `session:status`,
//!   `session:signIn`, `session:signOut`, `sync:status`.
//!
//! - [`people`]: the organisation's list (`ipc/identityCommands.ts`): `people:list`, `people:me`,
//!   `people:invite`, `people:setAdmin`, `auth:acceptInvitation`, `auth:signIn`, `devices:list`,
//!   `devices:revoke`, `groups:save`, `groups:delete`, `steps:setOwner`, `items:authority`, over
//!   [`secrets`] (`identity/secrets.ts`).
//! - [`policy`]: what the organisation publishes (`ipc/policyCommands.ts`): `policy:get`,
//!   `policy:save`, `policy:setSecret`, `policy:clearSecret`.
//!
//! The sign-in is read where the device record reads it ([`crate::core::record::session`]), so
//! what these write reaches the core's supervisor on the next thing it asks of its record. Parity:
//! `apps/desktop/src/main/shell/ported.identity.test.ts` records `ported-identity.json` through
//! the TypeScript backend's handlers against the headless record server, and
//! `apps/shell/tests/ported/identity.rs` replays it against a loopback server answering each
//! exchange as recorded.

mod checks;
pub mod people;
pub mod policy;
pub mod secrets;
pub mod session;

use std::rc::Rc;

use serde_json::Value;

use super::checks::{Checked, done};
use crate::core::record::session::SessionStore;
use crate::core::store::{Outcome, Store};
use crate::core::supervisor::seams::LocalFuture;
use crate::ported::{check_void, object, ok, refused};

/// The channels answered here.
pub const CHANNELS: [&str; 20] = [
    "session:status",
    "session:signIn",
    "session:signOut",
    "sync:status",
    "people:list",
    "people:me",
    "people:invite",
    "people:setAdmin",
    "auth:acceptInvitation",
    "auth:signIn",
    "devices:list",
    "devices:revoke",
    "groups:save",
    "groups:delete",
    "steps:setOwner",
    "items:authority",
    "policy:get",
    "policy:save",
    "policy:setSecret",
    "policy:clearSecret",
];

/// What the handlers need: the database, this machine's sign-in, and what it calls itself.
#[derive(Clone)]
pub struct Identity {
    pub store: Rc<Store>,
    pub session: Rc<SessionStore>,
    /// `thisMachineName`, which a replay hands the recording's.
    pub machine_name: Rc<dyn Fn() -> String>,
    /// `mintSecret()`, which a replay hands the recording's.
    pub mint: Rc<dyn Fn() -> String>,
    /// A password's sixteen random bytes of salt, which a replay hands the recording's.
    pub salt: Rc<dyn Fn() -> Vec<u8>>,
}

impl Identity {
    /// Over the device record the core's supervisor installed on this thread, which holds this
    /// machine's sign-in; none where there is none.
    pub fn installed(store: Rc<Store>) -> Option<Self> {
        let record = crate::core::record::device_record::installed()?;
        Some(Self {
            store,
            session: record.session(),
            machine_name: Rc::new(session::this_machine_name),
            mint: Rc::new(secrets::mint_secret),
            salt: Rc::new(|| secrets::random_bytes(16)),
        })
    }
}

/// `session:signIn`: `{ address: min(1).max(2000), email: min(1).max(320),
/// password: min(1).max(1024) }`.
fn sign_in(payload: Option<&Value>) -> Checked<session::SignIn> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let address = checks::bounded(fields, "address", 1, 2000, &mut issues);
    let email = checks::bounded(fields, "email", 1, 320, &mut issues);
    let password = checks::bounded(fields, "password", 1, 1024, &mut issues);
    let input = match (address, email, password) {
        (Some(address), Some(email), Some(password)) => Some(session::SignIn {
            address,
            email,
            password,
        }),
        _ => None,
    };
    done(input, issues)
}

/// `handleIpcRequest`'s answer to a handler that threw.
fn internal_error(channel: &str, error: &str) -> Value {
    eprintln!("[eo-core] {channel} could not be answered: {error}");
    serde_json::json!({ "ok": false, "error": { "message": "Internal error" } })
}

/// `channel`'s answer to `payload`, in the envelope; `None` for a channel not held here.
pub fn answer(
    identity: &Identity,
    channel: &str,
    payload: Option<&Value>,
) -> Option<LocalFuture<Value>> {
    let store = Rc::clone(&identity.store);
    let held = Rc::clone(&identity.session);
    let later: Result<LocalFuture<Outcome<Value>>, Vec<String>> = match channel {
        "session:status" => check_void(payload).map(|()| now(session::status(&held, &store))),
        "sync:status" => check_void(payload).map(|()| now(session::sync_status(&held, &store))),
        "session:signOut" => check_void(payload).map(|()| now(session::sign_out(&held, &store))),
        "session:signIn" => sign_in(payload).map(|input| {
            Box::pin(session::sign_in(
                held,
                store,
                input,
                Rc::clone(&identity.machine_name),
            )) as LocalFuture<Outcome<Value>>
        }),
        "people:list" => check_void(payload).map(|()| {
            let identity = identity.clone();
            later(async move { people::list_people_command(&identity).await })
        }),
        "people:me" => {
            checks::acting_only(payload).map(|acting| now(people::who_am_i(&store, &acting)))
        }
        "people:invite" => checks::invite(payload).map(|input| {
            let identity = identity.clone();
            later(async move { people::invite(&identity, input).await })
        }),
        "people:setAdmin" => checks::set_admin(payload).map(|(person, admin)| {
            let identity = identity.clone();
            later(async move { people::set_admin(&identity, person, admin).await })
        }),
        "auth:acceptInvitation" => {
            checks::accept(payload).map(|input| now(people::accept_invitation(identity, &input)))
        }
        "auth:signIn" => checks::server_sign_in(payload)
            .map(|input| now(people::server_sign_in(identity, &input))),
        "devices:list" => check_void(payload).map(|()| {
            let identity = identity.clone();
            later(async move { people::list_devices_command(&identity).await })
        }),
        "devices:revoke" => checks::one_string(payload, "deviceId").map(|device| {
            let identity = identity.clone();
            later(async move { people::revoke_device_command(&identity, device).await })
        }),
        "groups:save" => checks::save_group(payload).map(|input| {
            let identity = identity.clone();
            later(async move { people::save_group_command(&identity, input).await })
        }),
        "groups:delete" => checks::one_string(payload, "groupId").map(|group| {
            let identity = identity.clone();
            later(async move { people::delete_group_command(&identity, group).await })
        }),
        "steps:setOwner" => checks::step_owner(payload).map(|input| {
            let identity = identity.clone();
            later(async move { people::set_step_owner(&identity, input).await })
        }),
        "items:authority" => checks::item_authority(payload).map(|(item, acting)| {
            let identity = identity.clone();
            later(async move { people::item_authority(&identity, item, acting).await })
        }),
        "policy:get" => checks::acting_only(payload).map(|acting| {
            let identity = identity.clone();
            later(async move { policy::get(&identity, acting).await })
        }),
        "policy:save" => checks::save_policy(payload).map(|input| {
            let identity = identity.clone();
            later(async move { policy::save(&identity, input).await })
        }),
        "policy:setSecret" => checks::set_secret(payload).map(|input| {
            let identity = identity.clone();
            later(async move { policy::set_secret(&identity, input).await })
        }),
        "policy:clearSecret" => checks::clear_secret(payload).map(|input| {
            let identity = identity.clone();
            later(async move { policy::clear_secret(&identity, input).await })
        }),
        _ => return None,
    };
    let channel = channel.to_owned();
    Some(match later {
        Err(issues) => Box::pin(std::future::ready(refused(&channel, issues))),
        Ok(answering) => Box::pin(async move {
            match answering.await {
                Ok(data) => ok(data),
                Err(error) => internal_error(&channel, &error.0),
            }
        }),
    })
}

fn later(
    answer: impl std::future::Future<Output = Outcome<Value>> + 'static,
) -> LocalFuture<Outcome<Value>> {
    Box::pin(answer)
}

fn now(answer: Outcome<Value>) -> LocalFuture<Outcome<Value>> {
    Box::pin(std::future::ready(answer))
}
