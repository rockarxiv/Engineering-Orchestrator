//! The key Electron's `safeStorage` encrypts EO's secrets with (LINK.md, "The keychain").
//!
//! `safeStorage` is Chromium's `os_crypt`, the synchronous one: Electron 45 (Chromium 156)
//! reverts Chromium's removal of it in `patches/chromium/revert_oscrypt_remove_sync_backend.patch`,
//! which is where the sources cited below live (`components/os_crypt/sync/*`, BSD-licensed). Its
//! configuration is Electron's `ElectronBrowserMainParts::PostCreateMainMessageLoop`
//! (`shell/browser/electron_browser_main_parts.cc`, MIT): `product_name` and
//! `application_name` are both `app.getName()`, "EO", and Electron builds with
//! `allow_runtime_configurable_key_storage = true` (`build/args/all.gn`), so those names are
//! what libsecret, KWallet and the macOS Keychain are asked with.
//!
//! The shell finds the key and nothing else; the AES is the backend's
//! (`apps/desktop/src/main/secrets/osCrypt.ts`). Each platform's lookup is compiled only for
//! that platform.
//!
//! Like Chromium, a lookup that finds no password *makes one* and stores it — libsecret's
//! `AddRandomPasswordInLibsecret`, KWallet's `GenerateAndStorePassword`, the Keychain's
//! `AddRandomPasswordToKeychain`, DPAPI's `EncryptAndStoreKey` — so the first secret either app
//! writes is written under the key the other will find.

#[cfg(not(windows))]
pub use eo_core::keychain::kdf;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::path::Path;

use base64::Engine as _;

use crate::link::Keychain;

pub(crate) fn base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `EO_PASSWORD_STORE=basic` on macOS: the Keychain is not asked, and there is no key, as when
/// Chromium's Keychain lookup fails (`isEncryptionAvailable()` false).
///
/// Chromium reads `--password-store` on Linux alone, so Electron on macOS ignored the variable;
/// only the e2e and the smoke tests set it, for Chromium's plaintext store as Playwright forces it
/// on an Electron test. On macOS Playwright passes Chromium `--use-mock-keychain` for the same
/// reason, and this is the shell's equivalent: a launch whose `HOME` is a scratch directory has no
/// login keychain, and storing EO's key there makes the Security framework ask, on the main
/// thread and before any window, for a keychain nobody is there to create.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn darwin_without_keychain(env: &dyn Fn(&str) -> Option<String>) -> Option<Keychain> {
    (env("EO_PASSWORD_STORE").as_deref() == Some("basic")).then(|| Keychain {
        scheme: "darwin",
        v10: None,
        v11: None,
        backend: "basic_text".into(),
        available: false,
    })
}

/// The keychain for this user, as `hello.keychain` carries it.
pub fn find(user_data: &Path) -> Keychain {
    #[cfg(target_os = "linux")]
    {
        let _ = user_data;
        linux::find(&|name| std::env::var(name).ok())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = user_data;
        darwin_without_keychain(&|name| std::env::var(name).ok()).unwrap_or_else(macos::find)
    }
    #[cfg(windows)]
    {
        windows::find(user_data)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = user_data;
        Keychain {
            scheme: "linux",
            v10: None,
            v11: None,
            backend: "unknown".into(),
            available: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_on_macos_leaves_the_keychain_unasked_and_encryption_unavailable() {
        let basic = darwin_without_keychain(&|name| {
            (name == "EO_PASSWORD_STORE").then(|| "basic".to_owned())
        })
        .expect("basic is the Keychain left alone");
        assert_eq!(
            basic,
            Keychain {
                scheme: "darwin",
                v10: None,
                v11: None,
                backend: "basic_text".into(),
                available: false,
            }
        );
        // Unset, or any other store, is the Keychain as Electron asks it.
        assert_eq!(darwin_without_keychain(&|_| None), None);
        assert_eq!(
            darwin_without_keychain(&|_| Some("gnome-libsecret".to_owned())),
            None
        );
    }
}
