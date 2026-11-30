//! linux: which store Chromium picks, and the password it keeps there.
//!
//! Chromium 156's `components/os_crypt/sync` (as Electron 45 restores it):
//!
//! - **Which store** (`key_storage_util_linux.cc`, `SelectBackend`): `--password-store` names
//!   one outright; otherwise the desktop environment (`base/nix/xdg_util.cc`,
//!   `GetDesktopEnvironment`) picks: KDE 4/5/6 → KWallet, KWallet 5, KWallet 6; GNOME, Unity,
//!   Cinnamon, Deepin, Pantheon, UKUI, XFCE, COSMIC → libsecret; anything else → `basic_text`.
//!   EO's Electron entry point passes `EO_PASSWORD_STORE` as `--password-store`
//!   (`apps/desktop/src/main/index.ts`), so the shell reads the same variable.
//! - **libsecret** (`key_storage_libsecret.cc`): schema `chrome_libsecret_os_crypt_password_v2`
//!   with `SECRET_SCHEMA_DONT_MATCH_NAME`, so items are found by the one attribute
//!   `application` = `"EO"` (`config.application_name`); the item's label is `KeyStorageLinux::kKey`,
//!   `"Chromium Safe Storage"` (Electron is not Google Chrome branded). A search that finds none
//!   stores a new password, base64 of 16 random bytes, in the default collection.
//! - **KWallet** (`key_storage_kwallet.cc`, `kwallet_dbus.cc`): `org.kde.kwalletd{,5,6}` at
//!   `/modules/kwalletd{,5,6}`, interface `org.kde.KWallet`; the network wallet, folder
//!   `"Chromium Keys"`, entry `"Chromium Safe Storage"`, app id `"EO"` (`config.product_name`).
//! - **The key** (`os_crypt_linux.cc`): `v10` is always `peanuts`; `v11` is PBKDF2 of the
//!   password, and `IsEncryptionAvailable()` is whether there is one.
//!
//! `getSelectedStorageBackend()` reports the store *selected*, even when it could not be used
//! (`BrowserProcessImpl::SetLinuxStorageBackend`), and so does `backend` here.

use std::collections::HashMap;

use crate::keychain::{base64, kdf};
use crate::link::Keychain;

/// `KeyStorageLinux::kKey` for a non-Chrome-branded build.
pub const KEY_NAME: &str = "Chromium Safe Storage";
/// `KeyStorageLinux::kFolderName` for a non-Chrome-branded build.
pub const KWALLET_FOLDER: &str = "Chromium Keys";
/// `kKeystoreSchemaV2`'s name.
pub const LIBSECRET_SCHEMA: &str = "chrome_libsecret_os_crypt_password_v2";
/// Electron's `app.getName()`: both `application_name` and `product_name`.
pub const APPLICATION: &str = crate::paths::APP_NAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopEnvironment {
    Other,
    Cinnamon,
    Cosmic,
    Deepin,
    Gnome,
    Kde3,
    Kde4,
    Kde5,
    Kde6,
    Lxqt,
    Pantheon,
    Ukui,
    Unity,
    Xfce,
}

/// `base::nix::GetDesktopEnvironment`, line for line.
pub fn desktop_environment(env: &dyn Fn(&str) -> Option<String>) -> DesktopEnvironment {
    use DesktopEnvironment as D;
    let has = |name: &str| env(name).is_some();
    if let Some(current) = env("XDG_CURRENT_DESKTOP") {
        for value in current
            .split(':')
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            match value {
                "Unity" => {
                    let session = env("DESKTOP_SESSION").unwrap_or_default();
                    return if session.contains("gnome-fallback") {
                        D::Gnome
                    } else {
                        D::Unity
                    };
                }
                "Deepin" => return D::Deepin,
                "GNOME" => return D::Gnome,
                "X-Cinnamon" => return D::Cinnamon,
                "KDE" => {
                    return match env("KDE_SESSION_VERSION").as_deref() {
                        Some("5") => D::Kde5,
                        Some("6") => D::Kde6,
                        _ => D::Kde4,
                    };
                }
                "Pantheon" => return D::Pantheon,
                "XFCE" => return D::Xfce,
                "UKUI" => return D::Ukui,
                "LXQt" => return D::Lxqt,
                "COSMIC" => return D::Cosmic,
                _ => {}
            }
        }
    }
    let session = env("DESKTOP_SESSION").unwrap_or_default();
    match session.as_str() {
        "deepin" => return D::Deepin,
        "gnome" | "mate" => return D::Gnome,
        "kde4" | "kde-plasma" => return D::Kde4,
        "kde" => {
            return if has("KDE_SESSION_VERSION") {
                D::Kde4
            } else {
                D::Kde3
            };
        }
        "ukui" => return D::Ukui,
        _ => {}
    }
    if session.contains("xfce") || session == "xubuntu" {
        return D::Xfce;
    }
    if has("GNOME_DESKTOP_SESSION_ID") {
        return D::Gnome;
    }
    if has("KDE_FULL_SESSION") {
        return if has("KDE_SESSION_VERSION") {
            D::Kde4
        } else {
            D::Kde3
        };
    }
    D::Other
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    BasicText,
    GnomeLibsecret,
    Kwallet,
    Kwallet5,
    Kwallet6,
}

impl Backend {
    /// What Electron's `safeStorage.getSelectedStorageBackend()` says for it.
    pub const fn electron_name(self) -> &'static str {
        match self {
            Self::BasicText => "basic_text",
            Self::GnomeLibsecret => "gnome_libsecret",
            Self::Kwallet => "kwallet",
            Self::Kwallet5 => "kwallet5",
            Self::Kwallet6 => "kwallet6",
        }
    }
}

/// `os_crypt::SelectBackend`, with `use_backend` true: Electron only reads the preference file
/// that could turn it off under `--enable-encryption-selection`, which EO never passes.
pub fn select_backend(store: &str, desktop: DesktopEnvironment) -> Backend {
    use DesktopEnvironment as D;
    match store {
        "kwallet" => return Backend::Kwallet,
        "kwallet5" => return Backend::Kwallet5,
        "kwallet6" => return Backend::Kwallet6,
        "gnome-libsecret" => return Backend::GnomeLibsecret,
        "basic" => return Backend::BasicText,
        _ => {}
    }
    match desktop {
        D::Kde4 => Backend::Kwallet,
        D::Kde5 => Backend::Kwallet5,
        D::Kde6 => Backend::Kwallet6,
        D::Cinnamon
        | D::Deepin
        | D::Gnome
        | D::Pantheon
        | D::Ukui
        | D::Unity
        | D::Xfce
        | D::Cosmic => Backend::GnomeLibsecret,
        D::Kde3 | D::Lxqt | D::Other => Backend::BasicText,
    }
}

/// The variable EO's Electron entry point turns into `--password-store`.
pub const PASSWORD_STORE_VARIABLE: &str = "EO_PASSWORD_STORE";

/// The backend Electron would select in this environment.
pub fn selected_backend(env: &dyn Fn(&str) -> Option<String>) -> Backend {
    select_backend(
        &env(PASSWORD_STORE_VARIABLE).unwrap_or_default(),
        desktop_environment(env),
    )
}

/// What a store's password becomes in `hello.keychain`.
pub fn keychain_from(backend: Backend, password: Option<&str>) -> Keychain {
    let v11 = password.map(|password| base64(&kdf::linux_v11(password)));
    Keychain {
        scheme: "linux",
        v10: Some(base64(&kdf::linux_v10())),
        available: v11.is_some(),
        v11,
        backend: backend.electron_name().to_owned(),
    }
}

/// Finds the key for this session, asking the selected store.
pub fn find(env: &dyn Fn(&str) -> Option<String>) -> Keychain {
    let backend = selected_backend(env);
    let password = match backend {
        Backend::BasicText => None,
        Backend::GnomeLibsecret => tauri::async_runtime::block_on(libsecret_password())
            .unwrap_or_else(|error| {
                eprintln!("[eo-shell] libsecret had no key for EO: {error}");
                None
            }),
        Backend::Kwallet | Backend::Kwallet5 | Backend::Kwallet6 => {
            tauri::async_runtime::block_on(kwallet_password(backend)).unwrap_or_else(|error| {
                eprintln!("[eo-shell] KWallet had no key for EO: {error}");
                None
            })
        }
    };
    keychain_from(backend, password.as_deref())
}

/// A new password, as Chromium makes one: base64 of 16 random bytes.
fn new_password() -> String {
    base64(&rand::random::<[u8; 16]>())
}

/// `KeyStorageLibsecret::GetKeyImpl`.
pub async fn libsecret_password() -> Result<Option<String>, String> {
    use secret_service::{EncryptionType, SecretService};

    let text = |error: secret_service::Error| error.to_string();
    let service = SecretService::connect(EncryptionType::Dh)
        .await
        .map_err(text)?;
    let attributes = HashMap::from([("application", APPLICATION)]);
    let found = service
        .search_items(attributes.clone())
        .await
        .map_err(text)?;
    // SECRET_SEARCH_UNLOCK: an item behind a locked collection is unlocked, which may prompt.
    let item = match (found.unlocked.first(), found.locked.first()) {
        (Some(item), _) => Some(item),
        (None, Some(item)) => {
            item.unlock().await.map_err(text)?;
            Some(item)
        }
        (None, None) => None,
    };
    if let Some(item) = item {
        let secret = item.get_secret().await.map_err(text)?;
        return Ok(Some(String::from_utf8_lossy(&secret).into_owned()));
    }

    // AddRandomPasswordInLibsecret: `secret_password_store_sync` into the default collection,
    // which libsecret creates when there is none, with the schema's name as `xdg:schema`.
    let collection = match service.get_default_collection().await {
        Ok(collection) => collection,
        Err(_) => service
            .create_collection("Login", "default")
            .await
            .map_err(text)?,
    };
    collection.ensure_unlocked().await.map_err(text)?;
    let password = new_password();
    let mut stored = attributes;
    stored.insert("xdg:schema", LIBSECRET_SCHEMA);
    collection
        .create_item(KEY_NAME, stored, password.as_bytes(), true, "text/plain")
        .await
        .map_err(text)?;
    Ok(Some(password))
}

/// `kwallet_dbus.cc`'s service and path for each KWallet.
fn kwallet_address(backend: Backend) -> (&'static str, &'static str) {
    match backend {
        Backend::Kwallet6 => ("org.kde.kwalletd6", "/modules/kwalletd6"),
        Backend::Kwallet5 => ("org.kde.kwalletd5", "/modules/kwalletd5"),
        _ => ("org.kde.kwalletd", "/modules/kwalletd"),
    }
}

/// `KeyStorageKWallet::InitWallet` and `GetKeyImpl`.
///
/// Chromium asks klauncher to start kwalletd when it cannot be reached; here D-Bus activation
/// starts it on the first call where the session has a service file for it, and klauncher is
/// not asked.
pub async fn kwallet_password(backend: Backend) -> Result<Option<String>, String> {
    let (service, path) = kwallet_address(backend);
    let text = |error: zbus::Error| error.to_string();
    let connection = zbus::Connection::session().await.map_err(text)?;

    async fn call<B, R>(
        connection: &zbus::Connection,
        service: &str,
        path: &str,
        method: &str,
        body: &B,
    ) -> Result<R, String>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        let reply = connection
            .call_method(Some(service), path, Some("org.kde.KWallet"), method, body)
            .await
            .map_err(|error| format!("{method}: {error}"))?;
        reply
            .body()
            .deserialize::<R>()
            .map_err(|error| format!("{method}: {error}"))
    }

    let enabled: bool = call(&connection, service, path, "isEnabled", &()).await?;
    if !enabled {
        return Err("KWallet is not enabled".into());
    }
    let wallet: String = call(&connection, service, path, "networkWallet", &()).await?;
    let handle: i32 = call(
        &connection,
        service,
        path,
        "open",
        &(wallet.as_str(), 0i64, APPLICATION),
    )
    .await?;
    if handle < 0 {
        return Err("KWallet refused to open the wallet".into());
    }
    let result = async {
        let has_folder: bool = call(
            &connection,
            service,
            path,
            "hasFolder",
            &(handle, KWALLET_FOLDER, APPLICATION),
        )
        .await?;
        if !has_folder {
            let created: bool = call(
                &connection,
                service,
                path,
                "createFolder",
                &(handle, KWALLET_FOLDER, APPLICATION),
            )
            .await?;
            if !created {
                return Err("KWallet would not create the folder".to_owned());
            }
        }
        let entry = (handle, KWALLET_FOLDER, KEY_NAME, APPLICATION);
        let has_entry: bool = call(&connection, service, path, "hasEntry", &entry).await?;
        let mut existing = None;
        if has_entry {
            // KWalletDBus::Type::kPassword is 1; anything else is removed and replaced.
            let kind: i32 = call(&connection, service, path, "entryType", &entry).await?;
            if kind == 1 {
                let password: String =
                    call(&connection, service, path, "readPassword", &entry).await?;
                existing = Some(password).filter(|password| !password.is_empty());
            } else {
                let _: i32 = call(&connection, service, path, "removeEntry", &entry).await?;
            }
        }
        if let Some(password) = existing {
            return Ok(Some(password));
        }
        let password = new_password();
        let written: i32 = call(
            &connection,
            service,
            path,
            "writePassword",
            &(
                handle,
                KWALLET_FOLDER,
                KEY_NAME,
                password.as_str(),
                APPLICATION,
            ),
        )
        .await?;
        if written != 0 {
            return Err("KWallet would not store the password".to_owned());
        }
        Ok(Some(password))
    }
    .await;
    let _: Result<i32, String> = call(
        &connection,
        service,
        path,
        "close",
        &(handle, false, APPLICATION),
    )
    .await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use DesktopEnvironment as D;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn the_desktop_is_read_as_chromium_reads_it() {
        assert_eq!(desktop_environment(&env(&[])), D::Other);
        assert_eq!(
            desktop_environment(&env(&[("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")])),
            D::Gnome
        );
        assert_eq!(
            desktop_environment(&env(&[
                ("XDG_CURRENT_DESKTOP", "KDE"),
                ("KDE_SESSION_VERSION", "5")
            ])),
            D::Kde5
        );
        assert_eq!(
            desktop_environment(&env(&[
                ("XDG_CURRENT_DESKTOP", "KDE"),
                ("KDE_SESSION_VERSION", "6")
            ])),
            D::Kde6
        );
        assert_eq!(
            desktop_environment(&env(&[("XDG_CURRENT_DESKTOP", "KDE")])),
            D::Kde4
        );
        assert_eq!(
            desktop_environment(&env(&[
                ("XDG_CURRENT_DESKTOP", "Unity"),
                ("DESKTOP_SESSION", "gnome-fallback")
            ])),
            D::Gnome
        );
        assert_eq!(
            desktop_environment(&env(&[("XDG_CURRENT_DESKTOP", " X-Cinnamon ")])),
            D::Cinnamon
        );
        assert_eq!(
            desktop_environment(&env(&[("XDG_CURRENT_DESKTOP", "sway")])),
            D::Other
        );
        assert_eq!(
            desktop_environment(&env(&[("DESKTOP_SESSION", "xubuntu")])),
            D::Xfce
        );
        assert_eq!(
            desktop_environment(&env(&[("DESKTOP_SESSION", "kde")])),
            D::Kde3
        );
        assert_eq!(
            desktop_environment(&env(&[
                ("KDE_FULL_SESSION", "true"),
                ("KDE_SESSION_VERSION", "5")
            ])),
            D::Kde4
        );
        assert_eq!(
            desktop_environment(&env(&[("GNOME_DESKTOP_SESSION_ID", "x")])),
            D::Gnome
        );
    }

    #[test]
    fn a_named_store_overrides_the_desktop() {
        assert_eq!(select_backend("basic", D::Gnome), Backend::BasicText);
        assert_eq!(
            select_backend("gnome-libsecret", D::Other),
            Backend::GnomeLibsecret
        );
        assert_eq!(select_backend("kwallet6", D::Gnome), Backend::Kwallet6);
        assert_eq!(select_backend("", D::Kde5), Backend::Kwallet5);
        assert_eq!(select_backend("", D::Xfce), Backend::GnomeLibsecret);
        assert_eq!(select_backend("", D::Lxqt), Backend::BasicText);
        assert_eq!(select_backend("nonsense", D::Other), Backend::BasicText);
        assert_eq!(
            selected_backend(&env(&[
                (PASSWORD_STORE_VARIABLE, "basic"),
                ("XDG_CURRENT_DESKTOP", "GNOME")
            ])),
            Backend::BasicText
        );
    }

    #[test]
    fn basic_text_has_the_peanuts_key_and_is_not_available() {
        let keychain = keychain_from(Backend::BasicText, None);
        assert_eq!(keychain.backend, "basic_text");
        assert_eq!(keychain.v10.as_deref(), Some("/WIf5aK0AlOd+hR8qScneA=="));
        assert_eq!(keychain.v11, None);
        assert!(!keychain.available);
    }

    #[test]
    fn a_keyring_password_is_the_v11_key_and_makes_it_available() {
        let keychain = keychain_from(Backend::GnomeLibsecret, Some("k7Wq9RkV1bP0dQm3hXr2YA=="));
        assert_eq!(keychain.backend, "gnome_libsecret");
        assert_eq!(
            keychain.v11.as_deref(),
            Some(base64(&kdf::linux_v11("k7Wq9RkV1bP0dQm3hXr2YA==")).as_str())
        );
        assert!(keychain.available);
        // A keyring that was selected and failed is still the one reported, as Electron does.
        assert!(!keychain_from(Backend::Kwallet5, None).available);
        assert_eq!(keychain_from(Backend::Kwallet5, None).backend, "kwallet5");
    }

    #[test]
    fn new_passwords_are_chromiums_shape() {
        let password = new_password();
        assert_eq!(password.len(), 24);
        assert_ne!(password, new_password());
    }
}
