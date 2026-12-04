//! Windows' own programs by their System32 paths (EO-389): `systemTar.ts`, ported.
//!
//! PATH is the caller's to narrow — a Git Bash, a test — and whether EO can find or end a process
//! tree must not hang on it; and `%SystemRoot%\System32\tar.exe` is bsdtar, where a `tar.exe`
//! found on PATH may be Git's GNU tar, which reads `C:\...` as a remote host. So these are named
//! by absolute path and PATH is never consulted.
//!
//! `win32.join`'s answer on every platform, so the same string comes back wherever it is asked.

use crate::Env;

/// Where Windows is when `SystemRoot` does not say.
pub const DEFAULT_SYSTEM_ROOT: &str = "C:\\Windows";

/// `%SystemRoot%\System32\tar.exe`.
pub fn windows_system_tar(env: Option<&Env>) -> String {
    windows_system_executable("tar.exe", env)
}

/// Any of Windows' own programs under System32, by absolute path. `env` is the environment to
/// read `SystemRoot` from; this process's where `None`.
pub fn windows_system_executable(relative: &str, env: Option<&Env>) -> String {
    // Windows environment variable names are case-insensitive, and the process environment
    // honours that on Windows only; a copied environment may carry either spelling.
    let configured = crate::env_var(env, "SystemRoot")
        .or_else(|| crate::env_var(env, "SYSTEMROOT"))
        .unwrap_or_default();
    // An unset variable and an empty one are the same absence, and a relative one would put the
    // lookup back at the mercy of the working directory.
    let root = if win32_is_absolute(&configured) {
        configured.as_str()
    } else {
        DEFAULT_SYSTEM_ROOT
    };
    win32_join(&[root, "System32", relative])
}

fn is_separator(c: char) -> bool {
    c == '\\' || c == '/'
}

/// `path.win32.isAbsolute`.
pub fn win32_is_absolute(path: &str) -> bool {
    let mut chars = path.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(first), _, _) if is_separator(first) => true,
        (Some(drive), Some(':'), Some(third)) => drive.is_ascii_alphabetic() && is_separator(third),
        _ => false,
    }
}

/// `path.win32.join` for the paths it is given here: joined with `\`, separators collapsed, `.`
/// and `..` resolved, a drive or a leading `\\` kept.
pub fn win32_join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\\")
        .replace('/', "\\");
    if joined.is_empty() {
        return ".".to_string();
    }
    let (device, rest) = match joined.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => joined.split_at(2),
        _ => ("", joined.as_str()),
    };
    let unc = device.is_empty() && rest.starts_with("\\\\");
    let absolute = rest.starts_with('\\');
    let trailing = rest.ends_with('\\');
    let mut segments: Vec<&str> = Vec::new();
    for segment in rest.split('\\') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else if !absolute {
                    segments.push(segment);
                }
            }
            _ => segments.push(segment),
        }
    }
    let mut out = String::from(device);
    if unc {
        out.push_str("\\\\");
    } else if absolute {
        out.push('\\');
    }
    out.push_str(&segments.join("\\"));
    if trailing && !segments.is_empty() {
        out.push('\\');
    }
    if out.is_empty() {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect()
    }

    #[test]
    fn names_system32_by_its_absolute_path() {
        assert_eq!(
            windows_system_tar(Some(&env(&[("SystemRoot", "D:\\Win")]))),
            "D:\\Win\\System32\\tar.exe"
        );
        assert_eq!(
            windows_system_executable("taskkill.exe", Some(&env(&[("SYSTEMROOT", "C:\\W")]))),
            "C:\\W\\System32\\taskkill.exe"
        );
        assert_eq!(
            windows_system_tar(Some(&env(&[("SystemRoot", "relative")]))),
            "C:\\Windows\\System32\\tar.exe"
        );
        assert_eq!(
            windows_system_tar(Some(&env(&[]))),
            "C:\\Windows\\System32\\tar.exe"
        );
        assert_eq!(
            windows_system_executable("WindowsPowerShell\\v1.0\\powershell.exe", Some(&env(&[]))),
            "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"
        );
    }
}
