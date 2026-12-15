//! win32: the AES-256 key in `<userData>\Local State`, wrapped with DPAPI.
//!
//! Chromium's `components/os_crypt/sync/os_crypt_win.cc`: `os_crypt.encrypted_key` is base64 of
//! `"DPAPI"` followed by `CryptProtectData` of a 32-byte random key. `InitWithExistingKey` reads
//! it back with `CryptUnprotectData`; when there is none, or DPAPI will not unwrap it, `Init` makes a key, wraps it with
//! `CRYPTPROTECT_AUDIT`, and stores it with `os_crypt.audit_enabled: true`. The shell does the
//! same, keeping every other key the file holds.

use std::path::Path;

use base64::Engine as _;
use serde_json::{Map, Value};

use crate::keychain::base64;
use crate::link::Keychain;

const PREFIX: &[u8] = b"DPAPI";
const KEY_BYTES: usize = 32;

/// The DPAPI calls, the only `unsafe` in the shell.
#[allow(unsafe_code)]
mod dpapi {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_AUDIT, CryptProtectData, CryptUnprotectData,
    };

    fn call(input: &[u8], protect: bool) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(input.len()).ok()?,
            pbData: input.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        // SAFETY: `input` points at `input.len()` readable bytes that outlive the call, which
        // only reads them; every optional pointer is null, as the API allows; `output` is a
        // valid place for the API to write the blob it allocates.
        let ok = unsafe {
            if protect {
                CryptProtectData(
                    &input,
                    null(),
                    null(),
                    null(),
                    null(),
                    CRYPTPROTECT_AUDIT,
                    &mut output,
                )
            } else {
                CryptUnprotectData(&input, null_mut(), null(), null(), null(), 0, &mut output)
            }
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        // SAFETY: on success the API has set `output` to `cbData` bytes it allocated with
        // LocalAlloc; they are copied out once, and then freed exactly once, as it documents.
        let bytes =
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
        unsafe { LocalFree(output.pbData.cast()) };
        Some(bytes)
    }

    pub fn unprotect(blob: &[u8]) -> Option<Vec<u8>> {
        call(blob, false)
    }

    pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
        call(plain, true)
    }
}

fn read_local_state(path: &Path) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

/// `OSCryptImpl::InitWithExistingKey`'s three outcomes that matter here.
enum Existing {
    Key(Vec<u8>),
    /// Absent, or there and DPAPI would not unwrap it: Chromium makes a new key for both.
    Replace,
    /// There without its `DPAPI` prefix: Chromium gives up, and so does the shell.
    InvalidFormat,
}

fn existing_key(state: &Map<String, Value>) -> Existing {
    let Some(encoded) = state
        .get("os_crypt")
        .and_then(|c| c.get("encrypted_key"))
        .and_then(Value::as_str)
    else {
        return Existing::Replace;
    };
    let wrapped = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .unwrap_or_default();
    let Some(blob) = wrapped.strip_prefix(PREFIX) else {
        return Existing::InvalidFormat;
    };
    match dpapi::unprotect(blob) {
        Some(key) => Existing::Key(key),
        None => Existing::Replace,
    }
}

fn new_key(path: &Path, mut state: Map<String, Value>) -> Option<Vec<u8>> {
    let key = rand::random::<[u8; KEY_BYTES]>().to_vec();
    let mut wrapped = PREFIX.to_vec();
    wrapped.extend(dpapi::protect(&key)?);
    let os_crypt = state
        .entry("os_crypt")
        .or_insert_with(|| Value::Object(Map::new()));
    if !os_crypt.is_object() {
        *os_crypt = Value::Object(Map::new());
    }
    if let Value::Object(os_crypt) = os_crypt {
        os_crypt.insert("encrypted_key".into(), base64(&wrapped).into());
        os_crypt.insert("audit_enabled".into(), true.into());
    }
    std::fs::create_dir_all(path.parent()?).ok()?;
    let temporary = path.with_extension("eo-shell");
    std::fs::write(&temporary, Value::Object(state).to_string()).ok()?;
    std::fs::rename(&temporary, path).ok()?;
    Some(key)
}

pub fn find(user_data: &Path) -> Keychain {
    let path = user_data.join("Local State");
    let state = read_local_state(&path);
    let key = match existing_key(&state) {
        Existing::Key(key) => Some(key),
        Existing::Replace => new_key(&path, state),
        Existing::InvalidFormat => {
            eprintln!(
                "[eo-shell] Local State's os_crypt.encrypted_key has no DPAPI prefix; secrets are unavailable"
            );
            None
        }
    };
    let v10 = key.map(|key| base64(&key));
    Keychain {
        scheme: "win32",
        available: v10.is_some(),
        v10,
        v11: None,
        backend: "dpapi".into(),
    }
}
