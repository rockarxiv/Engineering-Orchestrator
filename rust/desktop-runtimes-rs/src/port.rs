//! The Rust port of the pure part of `apps/desktop/src/main/runtimes/`: `isSafeEntryPath`
//! from `tar.ts`.
//!
//! `runtimeSignedIn` is not ported: it drops a module-level auth cache and calls every
//! listener function registered with `onRuntimeSignedIn`, state and functions the bindings
//! cannot carry, so it stays in TypeScript at the bridge with the rest of the directory.

#![forbid(unsafe_code)]

/// Port of `isSafeEntryPath` (`apps/desktop/src/main/runtimes/tar.ts:90`).
pub fn is_safe_entry_path(path: String) -> Result<bool, String> {
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') {
        return Ok(false);
    }
    // `/^[A-Za-z]:/`
    if let [first, b':', ..] = path.as_bytes()
        && first.is_ascii_alphabetic()
    {
        return Ok(false);
    }
    // `!path.split(/[/\\]/).includes("..")`
    Ok(!path.split(['/', '\\']).any(|segment| segment == ".."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn safe(path: &str) -> Result<bool, String> {
        is_safe_entry_path(path.into())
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
}
