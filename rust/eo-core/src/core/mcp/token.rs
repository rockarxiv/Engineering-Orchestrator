//! The bearer an outside client presents (`mcpHost/token.ts`): minted here, kept as ciphertext
//! under `<userData>/mcp/token.bin` with the keychain `hello` names (the same os_crypt the
//! backend's `safeStorage` stand-in uses, `ported::secrets::OsCrypt`), and refused rather than
//! written where the keychain is not worth the name.
//!
//! And the admin host's per-turn bearers' arithmetic: 32 random bytes as base64url, compared in
//! constant time.

use std::path::{Path, PathBuf};

use base64::Engine;
use rand::RngCore;

use crate::link::Keychain;
use crate::ported::secrets::OsCrypt;

/// `TOKEN_BYTES`.
const TOKEN_BYTES: usize = 32;

const NO_KEYCHAIN: &str = "This machine has no OS keychain available, so EO cannot store the MCP server's token safely. On Linux that usually means no keyring is running (gnome-keyring or kwallet).";
const BASIC_TEXT: &str = "This machine's keychain is unlocked storage in disguise: Electron fell back to its `basic_text` backend, which uses a fixed password, so anything running as you could read the token. Start a keyring (gnome-keyring or kwallet) and enable the server again.";

/// Where the token is kept (`TokenStoreOptions`).
pub struct Tokens {
    pub directory: PathBuf,
    pub keychain: Keychain,
}

/// `newToken()`.
pub fn new_token() -> String {
    let mut bytes = [0_u8; TOKEN_BYTES];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// `randomUUID()`: a version 4 UUID, lower-case.
pub fn random_uuid() -> String {
    let mut bytes = [0_u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// `tokenMatches`: equal lengths first, then every byte, whatever differs.
pub fn token_matches(expected: &str, presented: &str) -> bool {
    let (a, b) = (expected.as_bytes(), presented.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0_u8, |seen, (x, y)| seen | (x ^ y)) == 0
}

fn token_file(directory: &Path) -> PathBuf {
    directory.join("token.bin")
}

impl Tokens {
    fn crypt(&self) -> OsCrypt {
        OsCrypt::from_keychain(&self.keychain)
    }

    /// `keychainUsable`.
    fn usable(&self) -> Result<(), String> {
        if !self.keychain.available {
            return Err(NO_KEYCHAIN.to_owned());
        }
        if self.keychain.backend == "basic_text" {
            return Err(BASIC_TEXT.to_owned());
        }
        Ok(())
    }

    /// `mintToken`: a new one written, the old one forgotten, or why not.
    pub fn mint(&self) -> Result<String, String> {
        self.usable()?;
        let token = new_token();
        let encrypted = self.crypt().encrypt_string(&token).map_err(str::to_owned)?;
        create_private_dir(&self.directory).map_err(|error| error.to_string())?;
        write_private(&token_file(&self.directory), &encrypted)
            .map_err(|error| error.to_string())?;
        Ok(token)
    }

    /// `readTokenValue`: the token, or `None` when none was minted or it cannot be read.
    pub fn read(&self) -> Option<String> {
        let encrypted = std::fs::read(token_file(&self.directory)).ok()?;
        self.crypt().decrypt_string(&encrypted).ok()
    }

    /// `ensureToken`.
    pub fn ensure(&self) -> Result<String, String> {
        match self.read() {
            Some(token) => Ok(token),
            None => self.mint(),
        }
    }
}

#[cfg(unix)]
fn create_private_dir(directory: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
}

#[cfg(not(unix))]
fn create_private_dir(directory: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)
}

/// `writeFileSync(path, bytes, { mode: 0o600 })`: the mode applies to a file it creates.
#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(bytes)
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}
