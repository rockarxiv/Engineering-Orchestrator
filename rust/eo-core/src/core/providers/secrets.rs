//! `mcp/serverSecrets.ts` and `policy/organisationSecrets.ts`: an attached MCP server's values
//! and the organisation's named values, each a `secret-<name>.bin` the keychain encrypted,
//! under `<userData>/mcp-server-secrets/<server id>/` and `<userData>/organisation-secrets/`.
//!
//! The store is a [`SecretStore`], as the TypeScript's `SecretStore` is an interface: the
//! shell's [`KeychainStore`] (os_crypt with the keys `hello` carries, `ported::secrets::OsCrypt`)
//! in production, a recording's own in a replay. A value is read at the moment it is asked and
//! never held, and nothing here writes one anywhere but its file.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::core::store::{Outcome, Thrown};
use crate::link::Keychain;
use crate::ported::secrets::OsCrypt;

/// What `secrets/store.ts`'s `SecretStore` answers.
pub trait SecretStore {
    /// `isEncryptionAvailable()`.
    fn is_encryption_available(&self) -> bool;
    /// `encryptString(value)`: the ciphertext, or what it threw.
    fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, String>;
    /// `decryptString(buffer)`: the text, or what it threw.
    fn decrypt_string(&self, encrypted: &[u8]) -> Result<String, String>;
    /// `getSelectedStorageBackend?.() ?? null`.
    fn selected_storage_backend(&self) -> Option<String>;
}

/// The shell's keychain: os_crypt with the keys `hello` carries, and the backend it named.
pub struct KeychainStore {
    crypt: OsCrypt,
    backend: String,
}

impl KeychainStore {
    pub fn new(keychain: &Keychain) -> Self {
        Self {
            crypt: OsCrypt::from_keychain(keychain),
            backend: keychain.backend.clone(),
        }
    }
}

impl SecretStore for KeychainStore {
    fn is_encryption_available(&self) -> bool {
        self.crypt.is_available()
    }
    fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, String> {
        self.crypt.encrypt_string(plain).map_err(str::to_owned)
    }
    fn decrypt_string(&self, encrypted: &[u8]) -> Result<String, String> {
        self.crypt.decrypt_string(encrypted).map_err(str::to_owned)
    }
    fn selected_storage_backend(&self) -> Option<String> {
        Some(self.backend.clone())
    }
}

/// `McpServerSecretsOptions` and `OrganisationSecretsOptions`: where, and with what.
#[derive(Clone, Copy)]
pub struct SecretsAt<'a> {
    pub directory: &'a Path,
    pub store: &'a dyn SecretStore,
}

/// `{ state: "value", value } | { state: "absent" } | { state: "unreadable" }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretRead {
    Value(String),
    Absent,
    Unreadable,
}

impl SecretRead {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Value(value) => json!({ "state": "value", "value": value }),
            Self::Absent => json!({ "state": "absent" }),
            Self::Unreadable => json!({ "state": "unreadable" }),
        }
    }

    pub fn state(&self) -> &'static str {
        match self {
            Self::Value(_) => "value",
            Self::Absent => "absent",
            Self::Unreadable => "unreadable",
        }
    }
}

/// `{ ok: true } | { ok: false, reason }`.
pub type Stored = Result<(), String>;

pub fn stored_json(stored: &Stored) -> Value {
    match stored {
        Ok(()) => json!({ "ok": true }),
        Err(reason) => json!({ "ok": false, "reason": reason }),
    }
}

const PREFIX: &str = "secret-";
const SUFFIX: &str = ".bin";

/// `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `/^[A-Za-z0-9-]+$/`.
fn is_server_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn refusal(text: &str) -> Thrown {
    Thrown(format!(
        "refusing to build a secret path from {}",
        serde_json::to_string(text).unwrap_or_default()
    ))
}

fn file_for(directory: &Path, name: &str) -> Outcome<PathBuf> {
    if !is_name(name) {
        return Err(refusal(name));
    }
    Ok(directory.join(format!("{PREFIX}{name}{SUFFIX}")))
}

fn read_entry(store: &dyn SecretStore, path: &Path) -> SecretRead {
    let Ok(encrypted) = fs::read(path) else {
        return SecretRead::Absent;
    };
    match store.decrypt_string(&encrypted) {
        Ok(value) => SecretRead::Value(value),
        Err(_) => SecretRead::Unreadable,
    }
}

/// The names of `secret-<name>.bin` files in a directory, in the order it lists them.
fn stored_files(directory: &Path) -> Option<Vec<String>> {
    let entries = fs::read_dir(directory).ok()?;
    Some(
        entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|entry| entry.starts_with(PREFIX) && entry.ends_with(SUFFIX))
            .filter(|entry| entry.len() >= PREFIX.len() + SUFFIX.len())
            .map(|entry| entry[PREFIX.len()..entry.len() - SUFFIX.len()].to_owned())
            .collect(),
    )
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    fs::write(path, bytes)
}

#[cfg(unix)]
fn make_private_directory(directory: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
}

#[cfg(not(unix))]
fn make_private_directory(directory: &Path) -> std::io::Result<()> {
    fs::create_dir_all(directory)
}

fn remove_forced(path: &Path, recursive: bool) {
    let removed = if recursive {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    // `force`: a missing path is not a failure.
    let _ = removed;
}

// ── mcp/serverSecrets.ts ────────────────────────────────────────────

/// `mcpKeychainStatus(store)`.
pub fn mcp_keychain_status(store: &dyn SecretStore) -> Value {
    let backend = store.selected_storage_backend();
    if !store.is_encryption_available() {
        return json!({
            "available": false,
            "backend": backend,
            "weak": false,
            "warning": "This machine has no OS keychain available, so EO cannot hold an MCP server's secrets safely. On Linux that usually means no keyring is running (gnome-keyring or kwallet).",
        });
    }
    if backend.as_deref() == Some("basic_text") {
        return json!({
            "available": true,
            "backend": backend,
            "weak": true,
            "warning": "This machine's keychain is unlocked storage in disguise: Electron fell back to its `basic_text` backend, which uses a fixed password, so anything running as you could read an MCP server's token. Start a keyring (gnome-keyring or kwallet) and set the value again.",
        });
    }
    json!({ "available": true, "backend": backend, "weak": false, "warning": null })
}

fn server_directory(at: SecretsAt<'_>, server_id: &str) -> Outcome<PathBuf> {
    if !is_server_id(server_id) {
        return Err(refusal(server_id));
    }
    Ok(at.directory.join(server_id))
}

/// `storeMcpServerSecret(options, serverId, name, value)`.
pub fn store_mcp_server_secret(
    at: SecretsAt<'_>,
    server_id: &str,
    name: &str,
    value: &str,
) -> Outcome<Stored> {
    let keychain = mcp_keychain_status(at.store);
    if keychain["available"] != true || keychain["weak"] == true {
        return Ok(Err(keychain["warning"]
            .as_str()
            .unwrap_or("This machine has no keychain EO can use.")
            .to_owned()));
    }
    let directory = server_directory(at, server_id)?;
    let path = file_for(&directory, name)?;
    let Ok(encrypted) = at.store.encrypt_string(value) else {
        return Ok(Err("This machine's keychain refused to encrypt that value, so nothing was stored. That usually means the keyring has locked or gone away since EO started — unlock it, or restart EO, and set the value again.".to_owned()));
    };
    if make_private_directory(&directory)
        .and_then(|()| write_private(&path, &encrypted))
        .is_err()
    {
        return Ok(Err("EO encrypted that value but could not write it to its own storage on this machine, so nothing was stored. Check that EO's data directory is writable and has space, and set the value again.".to_owned()));
    }
    Ok(Ok(()))
}

/// `readMcpServerSecretEntry(options, serverId, name)`.
pub fn read_mcp_server_secret_entry(
    at: SecretsAt<'_>,
    server_id: &str,
    name: &str,
) -> Outcome<SecretRead> {
    let path = file_for(&server_directory(at, server_id)?, name)?;
    Ok(read_entry(at.store, &path))
}

/// `readMcpServerSecret(options, serverId, name)`.
pub fn read_mcp_server_secret(
    at: SecretsAt<'_>,
    server_id: &str,
    name: &str,
) -> Outcome<Option<String>> {
    Ok(match read_mcp_server_secret_entry(at, server_id, name)? {
        SecretRead::Value(value) => Some(value),
        _ => None,
    })
}

fn server_stored_names(at: SecretsAt<'_>, server_id: &str) -> Outcome<Vec<String>> {
    let Some(mut names) = stored_files(&server_directory(at, server_id)?) else {
        return Ok(Vec::new());
    };
    names.retain(|name| is_name(name));
    names.sort_by(|a, b| super::paths::code_unit_compare(a, b));
    Ok(names)
}

fn names_in_state(at: SecretsAt<'_>, server_id: &str, state: &str) -> Outcome<Vec<String>> {
    let mut kept = Vec::new();
    for name in server_stored_names(at, server_id)? {
        if read_mcp_server_secret_entry(at, server_id, &name)?.state() == state {
            kept.push(name);
        }
    }
    Ok(kept)
}

/// `listMcpServerSecretNames(options, serverId)`.
pub fn list_mcp_server_secret_names(at: SecretsAt<'_>, server_id: &str) -> Outcome<Vec<String>> {
    names_in_state(at, server_id, "value")
}

/// `listMcpServerUnreadableNames(options, serverId)`.
pub fn list_mcp_server_unreadable_names(
    at: SecretsAt<'_>,
    server_id: &str,
) -> Outcome<Vec<String>> {
    names_in_state(at, server_id, "unreadable")
}

/// `clearMcpServerSecret(options, serverId, name)`.
pub fn clear_mcp_server_secret(at: SecretsAt<'_>, server_id: &str, name: &str) -> Outcome<()> {
    remove_forced(&file_for(&server_directory(at, server_id)?, name)?, false);
    Ok(())
}

/// `clearMcpServerSecrets(options, serverId)`.
pub fn clear_mcp_server_secrets(at: SecretsAt<'_>, server_id: &str) -> Outcome<()> {
    remove_forced(&server_directory(at, server_id)?, true);
    Ok(())
}

// ── policy/organisationSecrets.ts ───────────────────────────────────

/// `storeOrganisationSecret(options, name, value)`.
pub fn store_organisation_secret(at: SecretsAt<'_>, name: &str, value: &str) -> Outcome<Stored> {
    if !at.store.is_encryption_available() {
        return Ok(Err("This machine has nowhere safe to keep an organisation secret, so EO did not store it. On a desktop that usually means no keyring is running (gnome-keyring or kwallet); on a server it means EO_SECRET_KEY is not configured.".to_owned()));
    }
    fs::create_dir_all(at.directory).map_err(|error| Thrown(error.to_string()))?;
    let path = file_for(at.directory, name)?;
    let encrypted = at.store.encrypt_string(value).map_err(Thrown)?;
    write_private(&path, &encrypted).map_err(|error| Thrown(error.to_string()))?;
    Ok(Ok(()))
}

/// `readOrganisationSecretEntry(options, name)`.
pub fn read_organisation_secret_entry(at: SecretsAt<'_>, name: &str) -> Outcome<SecretRead> {
    let path = file_for(at.directory, name)?;
    Ok(read_entry(at.store, &path))
}

/// `readOrganisationSecret(options, name)`.
pub fn read_organisation_secret(at: SecretsAt<'_>, name: &str) -> Outcome<Option<String>> {
    Ok(match read_organisation_secret_entry(at, name)? {
        SecretRead::Value(value) => Some(value),
        _ => None,
    })
}

/// `listOrganisationSecretNames(options)`.
pub fn list_organisation_secret_names(at: SecretsAt<'_>) -> Outcome<Vec<String>> {
    let Some(names) = stored_files(at.directory) else {
        return Ok(Vec::new());
    };
    let mut kept = Vec::new();
    for name in names {
        if matches!(
            read_organisation_secret_entry(at, &name)?,
            SecretRead::Value(_)
        ) {
            kept.push(name);
        }
    }
    kept.sort_by(|a, b| super::paths::code_unit_compare(a, b));
    Ok(kept)
}

/// `clearOrganisationSecret(options, name)`.
pub fn clear_organisation_secret(at: SecretsAt<'_>, name: &str) -> Outcome<()> {
    remove_forced(&file_for(at.directory, name)?, false);
    Ok(())
}

/// `replaceOrganisationSecrets(options, values)`: `{ stored, refused }`, each sorted.
pub fn replace_organisation_secrets(
    at: SecretsAt<'_>,
    values: &serde_json::Map<String, Value>,
) -> Outcome<Value> {
    for name in list_organisation_secret_names(at)? {
        if !values.contains_key(&name) {
            clear_organisation_secret(at, &name)?;
        }
    }
    let mut stored = Vec::new();
    let mut refused = Vec::new();
    for (name, value) in super::fingerprint::js_entries(values) {
        let value = value.as_str().unwrap_or_default();
        match store_organisation_secret(at, name, value)? {
            Ok(()) => stored.push(name.clone()),
            Err(_) => refused.push(name.clone()),
        }
    }
    stored.sort_by(|a, b| super::paths::code_unit_compare(a, b));
    refused.sort_by(|a, b| super::paths::code_unit_compare(a, b));
    Ok(json!({ "stored": stored, "refused": refused }))
}

/// `forgetOrganisationSecrets(options)`.
pub fn forget_organisation_secrets(at: SecretsAt<'_>) {
    remove_forced(at.directory, true);
}

/// `organisationSecretValues(options)`.
pub fn organisation_secret_values(at: SecretsAt<'_>) -> Outcome<serde_json::Map<String, Value>> {
    let mut values = serde_json::Map::new();
    for name in list_organisation_secret_names(at)? {
        if let SecretRead::Value(value) = read_organisation_secret_entry(at, &name)? {
            values.insert(name, Value::String(value));
        }
    }
    Ok(values)
}
