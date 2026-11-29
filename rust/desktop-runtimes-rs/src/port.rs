//! The Rust port of the pure part of `apps/desktop/src/main/runtimes/`: `isSafeEntryPath`
//! from `tar.ts`.
//!
//! `runtimeSignedIn` is not ported: it drops a module-level auth cache and calls every
//! listener function registered with `onRuntimeSignedIn`, state and functions the bindings
//! cannot carry, so it stays in TypeScript at the bridge with the rest of the directory.

#![forbid(unsafe_code)]

use eo_js::{Js, Kind};
use serde_json::Value;

/// `path.startsWith(prefix)` on a value read from the input: throws as V8 does for a
/// receiver that is not a string.
fn starts_with(path: &Js<'_>, prefix: &str) -> Result<bool, String> {
    match path.kind() {
        Kind::String(_) => Ok(path.to_js_string().starts_with(prefix)),
        Kind::Undefined | Kind::Null => path.get("startsWith").map(|_| false),
        _ => Err("TypeError: path.startsWith is not a function".into()),
    }
}

/// Port of `isSafeEntryPath` (`apps/desktop/src/main/runtimes/tar.ts:90`).
pub fn is_safe_entry_path(path: Value) -> Result<bool, String> {
    let path = Js::of(&path);
    if path.is_str("") || starts_with(&path, "/")? || starts_with(&path, "\\")? {
        return Ok(false);
    }
    // Only strings get this far: `startsWith` threw for everything else.
    let text = path.to_js_string();
    // `/^[A-Za-z]:/`
    if let [first, b':', ..] = text.as_bytes()
        && first.is_ascii_alphabetic()
    {
        return Ok(false);
    }
    // `!path.split(/[/\\]/).includes("..")`
    Ok(!text.split(['/', '\\']).any(|segment| segment == ".."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn safe(path: &str) -> Result<bool, String> {
        is_safe_entry_path(json!(path))
    }

    #[test]
    fn refuses_roots_drives_and_parent_segments() {
        for path in ["", "/etc", "\\x", "C:x", "z:", "a/../b", "a\\..\\b", ".."] {
            assert_eq!(safe(path), Ok(false), "{path}");
        }
        for path in ["a/b", "..a/b", "a/...", "1:x", "é:x", "a/.b/c"] {
            assert_eq!(safe(path), Ok(true), "{path}");
        }
    }

    #[test]
    fn non_strings_throw_as_v8_does() {
        assert!(is_safe_entry_path(json!(null)).is_err_and(|e| e.contains("reading 'startsWith'")));
        assert_eq!(
            is_safe_entry_path(json!(1)),
            Err("TypeError: path.startsWith is not a function".into())
        );
    }
}
