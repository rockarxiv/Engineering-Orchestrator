//! This machine's sign-in, as its channels answer it (`ipc/sessionCommands.ts` over
//! `managed/session.ts`'s writers, and `record/syncStatus.ts`'s `syncStatus`): `session:status`,
//! `session:signIn`, `session:signOut` and `sync:status`.
//!
//! The sign-in asks the organisation's record for a device token with the person's password
//! (`auth:signIn` over S12a's [`ServerClient`], with no token of its own, so a 401 is a password
//! that was wrong rather than a device turned out), and keeps what it earns as the backend kept
//! it: the token and the organisation-secrets key in `managed/`, encrypted with the keychain's
//! key, and who signed in in `app_settings`. The device record reads both per call
//! ([`crate::core::record::session`]), so a sign-in here reaches the next thing it asks.

use std::path::Path;
use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::core::record::gated::server_address;
use crate::core::record::remote_record::{ServerClient, ServerClientOptions};
use crate::core::record::session::{
    ADDRESS_KEY, DEVICE_ID_KEY, DEVICE_NAME_KEY, EMAIL_KEY, IS_ADMIN_KEY, PERSON_ID_KEY,
    PERSON_NAME_KEY, REVOKED_KEY, SessionStore, forget_organisation_state,
};
use crate::core::record::sync_status::{OFFLINE_PROBLEM_KEY, OFFLINE_SINCE_KEY};
use crate::core::repo::settings::{clear_setting, get_setting, set_setting};
use crate::core::store::{Outcome, Store, Thrown};

/// `ORGANISATION_PEOPLE_KEY`: the organisation's list as this machine last read it.
pub const ORGANISATION_PEOPLE_KEY: &str = "managed.organisationPeople";

/// `SIGNED_OUT_BY_ORGANISATION_LINE` (`packages/core/src/identity.ts`).
pub const SIGNED_OUT_BY_ORGANISATION_LINE: &str =
    "This device was signed out by your organisation. Sign in again to keep using it.";

fn setting(db: &Store, key: &str, fallback: Value) -> Outcome<Value> {
    db.read(|connection| get_setting(connection, key, &fallback))
}

/// `sessionStatus(options)`, as the screens read it.
pub fn status(session: &SessionStore, db: &Store) -> Outcome<Value> {
    let address = setting(db, ADDRESS_KEY, json!(""))?;
    let email = setting(db, EMAIL_KEY, json!(""))?;
    if address == json!("") || email == json!("") {
        return Ok(json!({ "state": "signed-out" }));
    }
    if setting(db, REVOKED_KEY, json!(false))? == json!(true) {
        return Ok(json!({
            "state": "revoked",
            "address": address,
            "email": email,
            "line": SIGNED_OUT_BY_ORGANISATION_LINE,
        }));
    }
    if session.read_token().is_none() {
        return Ok(json!({ "state": "signed-out" }));
    }
    Ok(json!({
        "state": "signed-in",
        "address": address,
        "email": email,
        "personId": setting(db, PERSON_ID_KEY, json!(""))?,
        "personName": setting(db, PERSON_NAME_KEY, json!(""))?,
        "isAdmin": setting(db, IS_ADMIN_KEY, json!(false))?,
        "deviceId": setting(db, DEVICE_ID_KEY, json!(""))?,
        "deviceName": setting(db, DEVICE_NAME_KEY, json!(""))?,
    }))
}

/// Whether `status` is a sign-in.
pub fn signed_in(session: &SessionStore, db: &Store) -> Outcome<bool> {
    Ok(status(session, db)?["state"] == json!("signed-in"))
}

/// `rememberedDeviceId(options)`: the device id this machine last held.
fn remembered_device_id(db: &Store) -> Outcome<Option<String>> {
    Ok(match setting(db, DEVICE_ID_KEY, json!(""))? {
        Value::String(id) if !id.is_empty() => Some(id),
        _ => None,
    })
}

/// The name `--machine-name` gave this process (the harness's desktop), over the hostname.
static NAMED: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// What `thisMachineName` answers in this process from now on.
pub fn name_this_machine(name: &str) {
    let _ = NAMED.set(name.to_owned());
}

/// `thisMachineName()`: the hostname, or a sentence when there is none.
pub fn this_machine_name() -> String {
    if let Some(named) = NAMED.get() {
        return named.clone();
    }
    let name = hostname();
    let name = name.trim();
    if name.is_empty() {
        "an unnamed machine".to_owned()
    } else {
        name.to_owned()
    }
}

/// `os.hostname()`.
fn hostname() -> String {
    if cfg!(target_os = "linux") {
        return std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    }
    if cfg!(windows) {
        return std::env::var("COMPUTERNAME").unwrap_or_default();
    }
    std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
}

/// Writes `bytes` to `path` as `writeFileSync(path, bytes, { mode: 0o600 })` does.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options.open(path)?.write_all(bytes)
}

/// `writeToken(options, token)`: the keychain proved usable, then the token kept.
fn write_token(session: &SessionStore, token: &str) -> Outcome<Result<(), String>> {
    if !session.store.is_encryption_available() {
        return Ok(Err(
            "This machine has no OS keychain available, so EO cannot store your organisation's device token safely. \
             On Linux that usually means no keyring is running (gnome-keyring or kwallet)."
                .to_owned(),
        ));
    }
    if session.store.selected_storage_backend().as_deref() == Some("basic_text") {
        return Ok(Err(
            "This machine's keychain is unlocked storage in disguise: Electron fell back to its `basic_text` backend, \
             which uses a fixed password, so anything running as you could read your device token. \
             Start a keyring (gnome-keyring or kwallet) and sign in again."
                .to_owned(),
        ));
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(&session.directory)
        .map_err(|error| Thrown(error.to_string()))?;
    let encrypted = session.store.encrypt_string(token).map_err(Thrown)?;
    write_private(&session.directory.join("device-token.bin"), &encrypted)
        .map_err(|error| Thrown(error.to_string()))?;
    Ok(Ok(()))
}

/// `rememberSession(options, session)`: the token first, then the key, then who signed in.
fn remember_session(
    session: &SessionStore,
    db: &Store,
    address: &str,
    email: &str,
    earned: &Value,
    device_name: &str,
) -> Outcome<Result<(), String>> {
    let token = earned["token"].as_str().unwrap_or_default();
    if let Err(problem) = write_token(session, token)? {
        return Ok(Err(problem));
    }
    let key_file = session.directory.join("organisation-secrets-key.bin");
    match earned.get("secretsKey").and_then(Value::as_str) {
        None => {
            let _ = std::fs::remove_file(&key_file);
        }
        Some(key) => {
            let encrypted = session.store.encrypt_string(key).map_err(Thrown)?;
            write_private(&key_file, &encrypted).map_err(|error| Thrown(error.to_string()))?;
        }
    }
    let normalised = server_address::normalize_server_address(address.to_owned())
        .unwrap_or_else(|_| address.to_owned());
    let person = &earned["person"];
    set_setting(db, ADDRESS_KEY, &json!(normalised))?;
    set_setting(db, EMAIL_KEY, &json!(email))?;
    set_setting(db, PERSON_ID_KEY, &person["id"])?;
    set_setting(db, PERSON_NAME_KEY, &person["name"])?;
    set_setting(db, IS_ADMIN_KEY, &person["isAdmin"])?;
    set_setting(db, DEVICE_ID_KEY, &earned["deviceId"])?;
    set_setting(db, DEVICE_NAME_KEY, &json!(device_name))?;
    clear_setting(db, REVOKED_KEY)?;
    Ok(Ok(()))
}

/// `session:signIn`'s payload, as zod parsed it.
pub struct SignIn {
    pub address: String,
    pub email: String,
    pub password: String,
}

fn answered(session: &SessionStore, db: &Store, problem: Value) -> Outcome<Value> {
    Ok(json!({ "status": status(session, db)?, "problem": problem }))
}

/// `signInCommand(context, payload)`, then the handler's `config:changed` when it worked.
pub async fn sign_in(
    session: Rc<SessionStore>,
    db: Rc<Store>,
    input: SignIn,
    machine_name: Rc<dyn Fn() -> String>,
) -> Outcome<Value> {
    if let Ok(Value::String(refusal)) =
        server_address::server_address_refusal(input.address.clone())
    {
        return answered(&session, &db, json!(refusal));
    }
    let client = ServerClient::new(ServerClientOptions {
        address: input.address.clone(),
        token: None,
        on_signed_out: None,
        timeout_ms: None,
    })
    .map_err(Thrown)?;
    let device_name = machine_name();
    let mut request = Map::new();
    request.insert("email".into(), json!(input.email));
    request.insert("password".into(), json!(input.password));
    request.insert("deviceName".into(), json!(device_name));
    request.insert("runsWork".into(), json!(true));
    if let Some(device_id) = remembered_device_id(&db)? {
        request.insert("deviceId".into(), json!(device_id));
    }
    let answer = client.request("auth:signIn", &Value::Object(request)).await;
    if answer["ok"] != json!(true) {
        return answered(&session, &db, answer["error"]["message"].clone());
    }
    let data = &answer["data"];
    let earned = match data.get("session") {
        None | Some(Value::Null) => {
            let problem = match data.get("problem") {
                None | Some(Value::Null) => {
                    json!("That server refused the sign-in without saying why.")
                }
                Some(problem) => problem.clone(),
            };
            return answered(&session, &db, problem);
        }
        Some(earned) => earned.clone(),
    };
    if let Err(problem) = remember_session(
        &session,
        &db,
        client.address(),
        &input.email,
        &earned,
        &device_name,
    )? {
        return answered(&session, &db, json!(problem));
    }
    // The people list, the column heads and the top bar all change on a sign-in.
    db.push("config:changed", json!({}));
    answered(&session, &db, Value::Null)
}

/// `forgetSession(options)`, then the handler's `forgetOrganisationState` and `config:changed`.
pub fn sign_out(session: &SessionStore, db: &Store) -> Outcome<Value> {
    for key in [
        ADDRESS_KEY,
        EMAIL_KEY,
        PERSON_ID_KEY,
        PERSON_NAME_KEY,
        IS_ADMIN_KEY,
        DEVICE_ID_KEY,
        DEVICE_NAME_KEY,
        REVOKED_KEY,
        ORGANISATION_PEOPLE_KEY,
    ] {
        clear_setting(db, key)?;
    }
    // `forgetPublishedSections(db)`: a lock outliving the link that justified it is one nobody
    // could unlock.
    db.write(|connection| {
        connection.execute("DELETE FROM published_sections", [])?;
        Ok(())
    })?;
    let _ = std::fs::remove_file(session.directory.join("device-token.bin"));
    let _ = std::fs::remove_file(session.directory.join("organisation-secrets-key.bin"));
    forget_organisation_state(db, session.secrets())?;
    db.push("config:changed", json!({}));
    Ok(json!({ "status": status(session, db)? }))
}

/// `syncStatus(db, signedIn)`: how this machine is getting on with its record.
pub fn sync_status(session: &SessionStore, db: &Store) -> Outcome<Value> {
    let signed_in = signed_in(session, db)?;
    let (queued_item_ids, queued) = db.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT DISTINCT item_id FROM record_commands \
             WHERE record_commands.kind IN ('transition', 'claim', 'assign', 'takeover')",
        )?;
        let ids = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let queued: i64 =
            connection.query_row("SELECT count(*) FROM record_commands", [], |row| row.get(0))?;
        Ok((ids, queued))
    })?;
    if !signed_in {
        return Ok(json!({
            "state": "solo",
            "offlineSince": null,
            "queued": queued,
            "queuedItemIds": queued_item_ids,
            "problem": null,
        }));
    }
    let since = setting(db, OFFLINE_SINCE_KEY, json!(0))?;
    let online = since == json!(0);
    let problem = if online {
        Value::Null
    } else {
        match setting(db, OFFLINE_PROBLEM_KEY, json!(""))? {
            Value::String(text) if text.is_empty() => Value::Null,
            Value::Null | Value::Bool(false) => Value::Null,
            Value::Number(number) if number.as_f64() == Some(0.0) => Value::Null,
            problem => problem,
        }
    };
    Ok(json!({
        "state": if online { "online" } else { "offline" },
        "offlineSince": if online { Value::Null } else { since },
        "queued": queued,
        "queuedItemIds": queued_item_ids,
        "problem": problem,
    }))
}
