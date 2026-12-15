//! os_crypt's key derivations: PBKDF2-HMAC-SHA1 of a password, salt `saltysalt`, 16 bytes.
//!
//! - linux (`os_crypt_linux.cc`): 1 iteration. `v10` is the password `peanuts`, compiled into
//!   Chromium as `kV10Key`; `v11` is the password libsecret or KWallet keeps.
//! - darwin (`os_crypt_mac.mm`, `OSCryptImpl::DeriveKey`): 1003 iterations of the Keychain
//!   password.
//!
//! win32 derives nothing: its key is random and DPAPI-wrapped (`windows.rs`).

use pbkdf2::pbkdf2_hmac;
use sha1::Sha1;

const SALT: &[u8] = b"saltysalt";
pub const KEY_BYTES: usize = 16;

fn derive(password: &[u8], iterations: u32) -> [u8; KEY_BYTES] {
    let mut key = [0u8; KEY_BYTES];
    pbkdf2_hmac::<Sha1>(password, SALT, iterations, &mut key);
    key
}

/// linux's `basic_text` key, `v10`. On every OS, since the shell's replays of recordings made on
/// Linux (`apps/shell/tests/ported`) hand it to the core wherever they run.
pub fn linux_v10() -> [u8; KEY_BYTES] {
    derive(b"peanuts", 1)
}

/// linux's `v11` key, from the password libsecret or KWallet keeps for the app.
#[cfg(any(target_os = "linux", test))]
pub fn linux_v11(password: &str) -> [u8; KEY_BYTES] {
    derive(password.as_bytes(), 1)
}

/// darwin's `v10` key, from the `EO Safe Storage` Keychain password.
#[cfg(any(target_os = "macos", test))]
pub fn darwin_v10(password: &str) -> [u8; KEY_BYTES] {
    derive(password.as_bytes(), 1003)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn v10_is_chromiums_compiled_in_key() {
        // os_crypt_linux.cc: kV10Key.
        let chromium = [
            0xfd, 0x62, 0x1f, 0xe5, 0xa2, 0xb4, 0x02, 0x53, 0x9d, 0xfa, 0x14, 0x7c, 0xa9, 0x27,
            0x27, 0x78,
        ];
        assert_eq!(linux_v10(), chromium);
    }

    #[test]
    fn the_empty_password_is_chromiums_empty_key() {
        // os_crypt_linux.cc: kEmptyKey, which decryption retries with.
        let chromium = [
            0xd0, 0xd0, 0xec, 0x9c, 0x7d, 0x77, 0xd4, 0x3a, 0xc5, 0x41, 0x87, 0xfa, 0x48, 0x18,
            0xd1, 0x7f,
        ];
        assert_eq!(linux_v11(""), chromium);
    }

    #[test]
    fn keyring_and_keychain_keys_match_an_independent_pbkdf2() {
        // Python's hashlib.pbkdf2_hmac("sha1", password, b"saltysalt", n, 16).
        let password = "k7Wq9RkV1bP0dQm3hXr2YA==";
        assert_eq!(
            hex(&linux_v11(password)),
            "69ab50ed8fc3731f7795cc7a75317c87"
        );
        assert_eq!(
            hex(&darwin_v10(password)),
            "c95c129c0834eb336191081a910a3129"
        );
    }
}
