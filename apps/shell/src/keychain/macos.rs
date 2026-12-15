//! darwin: the Keychain's generic password for EO.
//!
//! Electron names it (`electron_browser_main_parts.cc`): service `app.getName() + " Safe
//! Storage"`, account `app.getName()`, so `"EO Safe Storage"` / `"EO"`. Chromium reads it
//! (`components/os_crypt/common/keychain_password_mac.mm`, `KeychainPassword::GetPassword`):
//! found, it is the password; not found (`errSecItemNotFound`), a new one, base64 of 16 random
//! bytes, is added; any other failure is no password, and `isEncryptionAvailable()` is false.
//! The key is PBKDF2 with 1003 iterations (`os_crypt_mac.mm`, `OSCryptImpl::DeriveKey`).
//!
//! The item's access list names the Electron app that created it, so the first time this
//! binary reads it macOS asks the person whether to allow it.

use security_framework::passwords::{get_generic_password, set_generic_password};

use crate::keychain::{base64, kdf};
use crate::link::Keychain;

const SERVICE: &str = "EO Safe Storage";
const ACCOUNT: &str = crate::paths::APP_NAME;
/// `errSecItemNotFound`.
const ITEM_NOT_FOUND: i32 = -25300;

fn password() -> Option<String> {
    match get_generic_password(SERVICE, ACCOUNT) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(error) if error.code() == ITEM_NOT_FOUND => {
            let password = base64(&rand::random::<[u8; 16]>());
            match set_generic_password(SERVICE, ACCOUNT, password.as_bytes()) {
                Ok(()) => Some(password),
                Err(error) => {
                    eprintln!("[eo-shell] the Keychain would not store EO's key: {error}");
                    None
                }
            }
        }
        Err(error) => {
            eprintln!("[eo-shell] the Keychain lookup for EO's key failed: {error}");
            None
        }
    }
}

pub fn find() -> Keychain {
    let v10 = password()
        .filter(|password| !password.is_empty())
        .map(|password| base64(&kdf::darwin_v10(&password)));
    Keychain {
        scheme: "darwin",
        available: v10.is_some(),
        v10,
        v11: None,
        backend: "keychain".into(),
    }
}
