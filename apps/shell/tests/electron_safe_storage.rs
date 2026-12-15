//! The shell's keys against ciphertexts real Electron 45 wrote with `safeStorage`
//! (tests/electron-safe-storage/generate.sh): the shell only finds keys, so this decrypts with
//! the same AES-128-CBC, IV of sixteen spaces, the backend's `osCrypt.ts` implements.
#![cfg(target_os = "linux")]

use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
use base64::Engine as _;
use eo_shell::keychain::{kdf, linux};
use serde_json::Value;

type Decryptor = cbc::Decryptor<aes::Aes128>;

fn decrypt(key: &[u8; 16], prefix: &str, cipher: &str) -> String {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cipher)
        .expect("base64");
    if bytes.is_empty() {
        // Electron encrypts "" to an empty buffer.
        return String::new();
    }
    let body = bytes
        .strip_prefix(prefix.as_bytes())
        .unwrap_or_else(|| panic!("a {prefix} ciphertext"));
    let plain = Decryptor::new(key.into(), &[b' '; 16].into())
        .decrypt_padded_vec_mut::<Pkcs7>(body)
        .expect("the shell's key decrypts what Electron wrote");
    String::from_utf8(plain).expect("utf-8")
}

fn vectors(record: &Value) -> Vec<(String, String)> {
    record["vectors"]
        .as_array()
        .expect("vectors")
        .iter()
        .map(|vector| {
            (
                vector["plain"].as_str().expect("plain").to_owned(),
                vector["cipher"].as_str().expect("cipher").to_owned(),
            )
        })
        .collect()
}

#[test]
fn basic_text_is_decrypted_with_the_shells_v10_key() {
    let record: Value =
        serde_json::from_str(include_str!("fixtures/electron-safe-storage-basic.json"))
            .expect("JSON");
    assert_eq!(record["electron"], "45.4.1");
    assert_eq!(record["name"], "EO");

    // What the shell reports is what Electron reported.
    let keychain = linux::keychain_from(linux::Backend::BasicText, None);
    assert_eq!(record["backend"], keychain.backend.as_str());
    assert_eq!(record["available"], keychain.available);

    let key = kdf::linux_v10();
    let reported = base64::engine::general_purpose::STANDARD
        .decode(keychain.v10.expect("v10"))
        .expect("base64");
    assert_eq!(reported, key);
    let all = vectors(&record);
    assert!(all.len() >= 3);
    for (plain, cipher) in all {
        assert_eq!(decrypt(&key, "v10", &cipher), plain);
    }
}

/// Needs the gnome-keyring Electron stored EO's password in, so it is run by generate.sh
/// inside that session rather than by `cargo test`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a running gnome-keyring that Electron has written to: tests/electron-safe-storage/generate.sh gnome-libsecret"]
async fn libsecret_key_matches_electron() {
    let path = std::env::var("EO_LIBSECRET_VECTORS").expect("EO_LIBSECRET_VECTORS");
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("the record")).expect("JSON");
    assert_eq!(record["backend"], "gnome_libsecret");
    assert_eq!(record["available"], true);

    let password = linux::libsecret_password()
        .await
        .expect("libsecret answered")
        .expect("a password for EO");
    let keychain = linux::keychain_from(linux::Backend::GnomeLibsecret, Some(&password));
    assert_eq!(record["backend"], keychain.backend.as_str());
    assert_eq!(record["available"], keychain.available);

    let key = kdf::linux_v11(&password);
    for (plain, cipher) in vectors(&record) {
        assert_eq!(decrypt(&key, "v11", &cipher), plain);
    }
    println!(
        "libsecret: the shell found Electron's password and its v11 key decrypts every vector"
    );
}

/// The other order: on an empty keyring the shell makes EO's password first, as Chromium would,
/// and Electron, started after, must find and use it (generate.sh runs
/// `libsecret_key_matches_electron` next).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an empty, running gnome-keyring: tests/electron-safe-storage/generate.sh gnome-libsecret-shell-first"]
async fn libsecret_password_is_made_where_electron_looks() {
    let made = linux::libsecret_password()
        .await
        .expect("libsecret answered")
        .expect("a new password");
    assert_eq!(made.len(), 24);
    let again = linux::libsecret_password()
        .await
        .expect("libsecret answered")
        .expect("the same password");
    assert_eq!(
        made, again,
        "a second lookup finds the password the first made"
    );
}
