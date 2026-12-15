//! What the core takes of the keychain: os_crypt's key derivations ([`kdf`]). Finding the key
//! itself (libsecret, KWallet, the macOS Keychain, DPAPI) is the shell's (`eo_shell::keychain`).

#[cfg(not(windows))]
pub mod kdf;
