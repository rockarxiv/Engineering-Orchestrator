//! This machine's sign-in to an organisation, as the core reads it (`managed/session.ts`'s
//! readers and `markRevoked`, `managed/directory.ts`), and what it does when it learns it was
//! turned out (`policy/forget.ts`, startMain's `turnedOut`).
//!
//! The sign-in is the backend's to write (`session:signIn`, `session:signOut`: the person's
//! password is asked of a server there, and the token is kept in this user's keychain), and the
//! core's to read, per call and never captured: the address and who signed in from
//! `app_settings`, the device token from `managed/device-token.bin`, decrypted with the same
//! keychain key the backend encrypted it with. So a sign-in reaches the core's device record on
//! the next thing it asks, as it reaches the TypeScript's, with nothing told across the link.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};

use super::remote_record::{RecordTransport, ServerClient, ServerClientOptions};
use crate::core::providers::secrets::{SecretStore, SecretsAt, forget_organisation_secrets};
use crate::core::repo::settings::{clear_setting, get_setting, set_setting};
use crate::core::store::{Outcome, Store};

/// `ADDRESS_KEY` and its kin (`managed/session.ts`, `identity/viewer.ts`).
pub const ADDRESS_KEY: &str = "managed.serverAddress";
pub const EMAIL_KEY: &str = "managed.email";
pub const PERSON_ID_KEY: &str = "managed.personId";
pub const PERSON_NAME_KEY: &str = "managed.personName";
pub const IS_ADMIN_KEY: &str = "managed.isAdmin";
pub const DEVICE_ID_KEY: &str = "managed.deviceId";
pub const DEVICE_NAME_KEY: &str = "managed.deviceName";
pub const REVOKED_KEY: &str = "managed.revoked";

/// `LOCAL_DEVICE_ID` (`record/device.ts`): the one machine a solo desktop's leases belong to.
pub const LOCAL_DEVICE_ID: &str = "local";

/// `POLICY_KEY` (`policy/policy.ts`).
pub const POLICY_KEY: &str = "policy.published";

/// `SessionStoreOptions` less the database: where the sign-in's secrets are, and how to read them.
#[derive(Clone)]
pub struct SessionStore {
    /// `userData/managed`.
    pub directory: PathBuf,
    /// `userData/organisation-secrets` (`policy/organisationSecrets.ts`).
    pub organisation_secrets: PathBuf,
    pub store: Rc<dyn SecretStore>,
}

/// `SessionStatus`, the three states a sign-in can be in.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionStatus {
    SignedOut,
    Revoked {
        address: Value,
        email: Value,
    },
    SignedIn {
        address: String,
        email: Value,
        person_id: Value,
        device_id: Value,
    },
}

fn setting(store: &Store, key: &str, fallback: Value) -> Outcome<Value> {
    store.read(|connection| get_setting(connection, key, &fallback))
}

impl SessionStore {
    /// The stores beside `user_data`, as startMain makes them.
    pub fn at(user_data: &Path, store: Rc<dyn SecretStore>) -> Self {
        Self {
            directory: user_data.join("managed"),
            organisation_secrets: user_data.join("organisation-secrets"),
            store,
        }
    }

    fn token_file(&self) -> PathBuf {
        self.directory.join("device-token.bin")
    }

    fn secrets_key_file(&self) -> PathBuf {
        self.directory.join("organisation-secrets-key.bin")
    }

    /// `readToken(options)`: the token, or none when there is none this machine can read.
    pub fn read_token(&self) -> Option<String> {
        let encrypted = std::fs::read(self.token_file()).ok()?;
        self.store.decrypt_string(&encrypted).ok()
    }

    /// `readSecretsKey(options)`.
    pub fn read_secrets_key(&self) -> Option<String> {
        let encrypted = std::fs::read(self.secrets_key_file()).ok()?;
        self.store.decrypt_string(&encrypted).ok()
    }

    /// `sessionStatus(options)`.
    pub fn status(&self, db: &Store) -> Outcome<SessionStatus> {
        let address = setting(db, ADDRESS_KEY, json!(""))?;
        let email = setting(db, EMAIL_KEY, json!(""))?;
        if address == json!("") || email == json!("") {
            return Ok(SessionStatus::SignedOut);
        }
        if setting(db, REVOKED_KEY, json!(false))? == json!(true) {
            return Ok(SessionStatus::Revoked { address, email });
        }
        if self.read_token().is_none() {
            return Ok(SessionStatus::SignedOut);
        }
        Ok(SessionStatus::SignedIn {
            address: address.as_str().map(str::to_owned).unwrap_or_default(),
            email,
            person_id: setting(db, PERSON_ID_KEY, json!(""))?,
            device_id: setting(db, DEVICE_ID_KEY, json!(""))?,
        })
    }

    /// `deviceIdentity(options)`: the row the organisation's Devices list holds for this machine
    /// while it is signed in, and `local` otherwise.
    pub fn device_identity(&self, db: &Store) -> Outcome<String> {
        Ok(match self.status(db)? {
            SessionStatus::SignedIn {
                device_id: Value::String(id),
                ..
            } if !id.is_empty() => id,
            _ => LOCAL_DEVICE_ID.to_owned(),
        })
    }

    /// `markRevoked(options)`: whether this was the moment this machine learned it was turned
    /// out.
    pub fn mark_revoked(&self, db: &Store) -> Outcome<bool> {
        if setting(db, ADDRESS_KEY, json!(""))? == json!("") {
            return Ok(false);
        }
        if setting(db, REVOKED_KEY, json!(false))? == json!(true) {
            return Ok(false);
        }
        set_setting(db, REVOKED_KEY, &json!(true))?;
        self.forget_token();
        Ok(true)
    }

    fn forget_token(&self) {
        let _ = std::fs::remove_file(self.token_file());
        let _ = std::fs::remove_file(self.secrets_key_file());
    }

    /// The organisation's secrets, where this machine keeps them.
    pub fn secrets(&self) -> SecretsAt<'_> {
        SecretsAt {
            directory: &self.organisation_secrets,
            store: &*self.store,
        }
    }

    /// startMain's `turnedOut`: `forgetOrganisationState(db, organisationSecrets)` and
    /// `config:changed`.
    pub fn turned_out(&self, db: &Store) -> Outcome<()> {
        forget_organisation_state(db, self.secrets())?;
        db.push("config:changed", json!({}));
        Ok(())
    }
}

/// `forgetOrganisationState(db, secrets)` (`policy/forget.ts`): the organisation's secret values,
/// then its cached policy.
pub fn forget_organisation_state(db: &Store, secrets: SecretsAt<'_>) -> Outcome<()> {
    forget_organisation_secrets(secrets);
    clear_setting(db, POLICY_KEY)
}

/// `createManagedDirectory(session, { onRevoked: turnedOut }).client()`: a transport carrying
/// this machine's device token, or none for a desktop that is not signed in. Built per call, so
/// a token that changed under it is never carried.
pub fn client(
    db: &Rc<Store>,
    session: &Rc<SessionStore>,
) -> Outcome<Option<Rc<dyn RecordTransport>>> {
    let SessionStatus::SignedIn { address, .. } = session.status(db)? else {
        return Ok(None);
    };
    let Some(token) = session.read_token() else {
        return Ok(None);
    };
    let weak_db = Rc::downgrade(db);
    let held = Rc::clone(session);
    let on_signed_out: Rc<dyn Fn()> = Rc::new(move || {
        let Some(db) = weak_db.upgrade() else {
            return;
        };
        match held.mark_revoked(&db) {
            Ok(true) => {
                if let Err(error) = held.turned_out(&db) {
                    eprintln!(
                        "[eo] what the organisation gave this machine could not be forgotten: {error}"
                    );
                }
            }
            Ok(false) => {}
            Err(error) => eprintln!("[eo] the revocation could not be recorded: {error}"),
        }
    });
    let client = ServerClient::new(ServerClientOptions {
        address,
        token: Some(token),
        on_signed_out: Some(on_signed_out),
        timeout_ms: None,
    })
    .map_err(crate::core::store::Thrown)?;
    Ok(Some(Rc::new(client)))
}
