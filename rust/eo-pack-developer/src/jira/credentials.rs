//! Where a Jira token lives (`packs/developer/jira/credentials.ts`, J-01): one file per
//! connection under `<userData>/credentials`, its ciphertext the OS keychain's (os_crypt, as the
//! backend's `safeStorage` writes it). Nothing about a token touches SQLite or crosses IPC.

use std::path::PathBuf;

use eo_core::ported::secrets::OsCrypt;
use serde_json::Value;

/// Where the tokens are and what decrypts them (`CredentialsOptions`).
pub struct Credentials {
    pub directory: PathBuf,
    pub crypt: OsCrypt,
}

/// `storeToken`'s refusal where the keychain cannot encrypt.
pub const NO_KEYCHAIN: &str = "This machine has no OS keychain available, so EO cannot store a Jira token safely. On Linux that usually means no keyring is running (gnome-keyring or kwallet).";

impl Credentials {
    /// The credentials under `<userData>/credentials`, decrypted with `keychain`.
    pub fn at(user_data: &std::path::Path, keychain: &eo_core::link::Keychain) -> Self {
        Self {
            directory: user_data.join("credentials"),
            crypt: OsCrypt::from_keychain(keychain),
        }
    }

    /// `fileFor(directory, ownerId)`: the file, or `fileFor`'s throw.
    fn file_for(&self, owner_id: &str) -> Result<PathBuf, String> {
        if owner_id.is_empty()
            || !owner_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(format!(
                "Error: refusing to build a credential path from {}",
                Value::String(owner_id.to_owned())
            ));
        }
        Ok(self.directory.join(format!("jira-{owner_id}.bin")))
    }

    /// `storeToken(options, ownerId, token)`: `Ok(Err(reason))` where the keychain cannot keep
    /// it; the error where the TypeScript throws.
    pub fn store(&self, owner_id: &str, token: &str) -> Result<Result<(), String>, String> {
        if !self.crypt.is_available() {
            return Ok(Err(NO_KEYCHAIN.to_owned()));
        }
        std::fs::create_dir_all(&self.directory).map_err(|error| error.to_string())?;
        let file = self.file_for(owner_id)?;
        let encrypted = self
            .crypt
            .encrypt_string(token)
            .map_err(|error| format!("Error: {error}"))?;
        write_private(&file, &encrypted).map_err(|error| error.to_string())?;
        Ok(Ok(()))
    }

    /// `readToken(options, ownerId)`: the token, or `None` when there is none or it does not
    /// decrypt (another machine's, another user's, a keychain reset). An owner id that could not
    /// be a file name is refused, as `fileFor` throws.
    pub fn read(&self, owner_id: &str) -> Result<Option<String>, String> {
        let Ok(encrypted) = std::fs::read(self.file_for(owner_id)?) else {
            return Ok(None);
        };
        Ok(self.crypt.decrypt_string(&encrypted).ok())
    }

    /// `hasToken`.
    pub fn has(&self, owner_id: &str) -> Result<bool, String> {
        Ok(self.read(owner_id)?.is_some())
    }

    /// `clearToken`: the file gone, whether or not it was there.
    pub fn clear(&self, owner_id: &str) -> Result<(), String> {
        let file = self.file_for(owner_id)?;
        match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// `rekeyJiraTokens(options, pairs)`: each token moved from the repository that held it to
    /// the connection that now does, never over one the connection has, and the old file removed
    /// only once the new one reads back. How many moved.
    pub fn rekey(&self, pairs: &[(String, String)]) -> Result<usize, String> {
        let mut moved = 0;
        for (repository_id, connection_id) in pairs {
            let Some(token) = self.read(repository_id)? else {
                continue;
            };
            if self.read(connection_id)?.is_none() {
                if self.store(connection_id, &token)?.is_err() {
                    continue;
                }
                moved += 1;
            }
            if self.read(connection_id)?.is_some() {
                self.clear(repository_id)?;
            }
        }
        Ok(moved)
    }
}

/// `writeFileSync(file, data, { mode: 0o600 })`: the mode applies to a file it creates.
fn write_private(file: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut handle = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(file)?;
        handle.write_all(data)
    }
    #[cfg(not(unix))]
    {
        std::fs::write(file, data)
    }
}
