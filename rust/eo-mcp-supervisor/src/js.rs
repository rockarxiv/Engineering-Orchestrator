//! What the Node runtime does for `superviseStdioServer.mjs` and this binary does for itself:
//! `Number()` of an environment variable, `randomUUID()`, `path.join` on POSIX, and the words
//! Node uses for a spawn that failed.

use crate::write_stderr;
use std::ffi::OsStr;

/// `Number(text)`: whitespace trimmed, empty is 0, decimal and `0x`/`0o`/`0b` integers,
/// `Infinity`; anything else is NaN.
pub fn number(text: &str) -> f64 {
    let trimmed = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if trimmed.is_empty() {
        return 0.0;
    }
    match trimmed {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    for (prefixes, radix) in [(["0x", "0X"], 16), (["0o", "0O"], 8), (["0b", "0B"], 2)] {
        if let Some(digits) = prefixes
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix))
        {
            if digits.is_empty() {
                return f64::NAN;
            }
            let mut value = 0.0_f64;
            for c in digits.chars() {
                match c.to_digit(radix) {
                    Some(digit) => value = value * f64::from(radix) + f64::from(digit),
                    None => return f64::NAN,
                }
            }
            return value;
        }
    }
    if decimal_literal(trimmed) {
        trimmed.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// `[+-]? (digits [. digits?] | . digits) ([eE] [+-]? digits)?` — what `Number` reads as a
/// decimal, and nothing Rust's float parser accepts beyond it (`inf`, `nan`).
fn decimal_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        index += 1;
    }
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let whole = digits(index);
    index += whole;
    let mut fraction = 0;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        fraction = digits(index);
        index += fraction;
    }
    if whole == 0 && fraction == 0 {
        return false;
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let exponent = digits(index);
        if exponent == 0 {
            return false;
        }
        index += exponent;
    }
    index == bytes.len()
}

/// `crypto.randomUUID()`: a version 4 UUID, from the operating system's randomness that std
/// seeds its hash keys with.
pub fn random_uuid() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let word = |salt: u64| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(salt);
        hasher.write_u128(nanos);
        hasher.finish().to_le_bytes()
    };
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&word(1));
    bytes[8..].copy_from_slice(&word(2));
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// `path.posix.join(...parts)`: the non-empty parts joined with `/`, then normalized — `.` and
/// empty segments dropped, `..` taken back where it can be, a trailing `/` kept.
#[cfg(any(unix, test))]
pub fn posix_join(parts: &[&[u8]]) -> Vec<u8> {
    let joined: Vec<u8> = parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(&b'/');
    if joined.is_empty() {
        return b".".to_vec();
    }
    let absolute = joined.first() == Some(&b'/');
    let trailing = joined.last() == Some(&b'/');
    let mut segments: Vec<&[u8]> = Vec::new();
    for segment in joined.split(|byte| *byte == b'/') {
        match segment {
            b"" | b"." => {}
            b".." => {
                if segments.last().is_some_and(|last| *last != b"..") {
                    segments.pop();
                } else if !absolute {
                    segments.push(segment);
                }
            }
            _ => segments.push(segment),
        }
    }
    let mut out = Vec::new();
    if absolute {
        out.push(b'/');
    }
    out.extend(segments.join(&b'/'));
    if out.is_empty() {
        out.push(b'.');
    }
    if trailing && out.last() != Some(&b'/') {
        out.push(b'/');
    }
    out
}

/// libuv's name for an error a spawn came back with, as Node puts it in a message.
fn error_name(error: &std::io::Error) -> String {
    let Some(code) = error.raw_os_error() else {
        return "UNKNOWN".to_string();
    };
    #[cfg(target_os = "linux")]
    let name = match code {
        1 => "EPERM",
        2 => "ENOENT",
        3 => "ESRCH",
        4 => "EINTR",
        5 => "EIO",
        6 => "ENXIO",
        7 => "E2BIG",
        8 => "ENOEXEC",
        9 => "EBADF",
        11 => "EAGAIN",
        12 => "ENOMEM",
        13 => "EACCES",
        14 => "EFAULT",
        16 => "EBUSY",
        17 => "EEXIST",
        19 => "ENODEV",
        20 => "ENOTDIR",
        21 => "EISDIR",
        22 => "EINVAL",
        23 => "ENFILE",
        24 => "EMFILE",
        26 => "ETXTBSY",
        36 => "ENAMETOOLONG",
        40 => "ELOOP",
        _ => "",
    };
    #[cfg(target_os = "macos")]
    let name = match code {
        1 => "EPERM",
        2 => "ENOENT",
        3 => "ESRCH",
        4 => "EINTR",
        5 => "EIO",
        6 => "ENXIO",
        7 => "E2BIG",
        8 => "ENOEXEC",
        9 => "EBADF",
        12 => "ENOMEM",
        13 => "EACCES",
        14 => "EFAULT",
        16 => "EBUSY",
        17 => "EEXIST",
        19 => "ENODEV",
        20 => "ENOTDIR",
        21 => "EISDIR",
        22 => "EINVAL",
        23 => "ENFILE",
        24 => "EMFILE",
        26 => "ETXTBSY",
        35 => "EAGAIN",
        62 => "ELOOP",
        63 => "ENAMETOOLONG",
        _ => "",
    };
    // libuv's translation of the Windows errors CreateProcess and its PATH search give.
    #[cfg(windows)]
    let name = match code {
        2 | 3 | 267 => "ENOENT",
        5 => "EPERM",
        8 => "ENOMEM",
        193 => "EFTYPE",
        206 => "ENAMETOOLONG",
        _ => "",
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let name = "";
    if name.is_empty() {
        format!("Unknown system error -{code}")
    } else {
        name.to_string()
    }
}

/// What a spawn that failed comes to.
///
/// Node reports five errors (`EACCES`, `EAGAIN`, `EMFILE`, `ENFILE`, `ENOENT`) as the child's
/// `error` event, and the file answers that with its own sentence and 127. Any other error
/// `spawn` throws where it stands, and the file has no handler for that: Node prints the
/// exception with its stack and exits 1. The stack names Node's own sources and the file's, so
/// it is the one thing here that cannot be the same bytes; its first line is.
pub fn spawn_failure(file: &OsStr, error: &std::io::Error) -> ! {
    let name = error_name(error);
    if !thrown_by_spawn(error) {
        write_stderr(&format!(
            "eo: could not start the supervised server: spawn {} {name}\n",
            file.to_string_lossy()
        ));
        std::process::exit(127);
    }
    write_stderr(&format!("Error: spawn {name}\n"));
    std::process::exit(1);
}

/// Whether Node's `spawn` throws `error` where it stands rather than reporting it as the child's
/// `error` event.
pub fn thrown_by_spawn(error: &std::io::Error) -> bool {
    !matches!(
        error_name(error).as_str(),
        "EACCES" | "EAGAIN" | "EMFILE" | "ENFILE" | "ENOENT"
    )
}

/// `spawn("")`: Node refuses an empty command before it tries anything, by throwing, which the
/// file does not catch — the first line of what Node prints, and its exit code.
pub fn empty_command() -> ! {
    write_stderr(
        "TypeError [ERR_INVALID_ARG_VALUE]: The argument 'file' cannot be empty. Received ''\n",
    );
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_reads_what_javascript_reads() {
        assert_eq!(number(""), 0.0);
        assert_eq!(number("  300 \n"), 300.0);
        assert_eq!(number("1e3"), 1000.0);
        assert_eq!(number(".5"), 0.5);
        assert_eq!(number("5."), 5.0);
        assert_eq!(number("-7"), -7.0);
        assert_eq!(number("0x10"), 16.0);
        assert_eq!(number("0b101"), 5.0);
        assert_eq!(number("Infinity"), f64::INFINITY);
        for nan in ["abc", "inf", "nan", "1e", "0x", "1 2", "--1", "."] {
            assert!(number(nan).is_nan(), "{nan}");
        }
    }

    #[test]
    fn posix_join_normalizes_as_node_does() {
        let join = |parts: &[&str]| {
            let parts: Vec<&[u8]> = parts.iter().map(|part| part.as_bytes()).collect();
            String::from_utf8(posix_join(&parts)).unwrap_or_default()
        };
        assert_eq!(join(&["/sys/fs/cgroup", "/"]), "/sys/fs/cgroup/");
        assert_eq!(
            join(&["/sys/fs/cgroup", "/user.slice/a"]),
            "/sys/fs/cgroup/user.slice/a"
        );
        assert_eq!(
            join(&["/sys/fs/cgroup/", "eo-server-1"]),
            "/sys/fs/cgroup/eo-server-1"
        );
        assert_eq!(join(&[".", "cmd"]), "cmd");
        assert_eq!(join(&["a/b", "../c"]), "a/c");
        assert_eq!(join(&["..", "x"]), "../x");
        assert_eq!(join(&["/", ".."]), "/");
        assert_eq!(join(&["", ""]), ".");
    }

    #[test]
    fn random_uuids_are_version_four_and_differ() {
        let one = random_uuid();
        let two = random_uuid();
        assert_ne!(one, two);
        assert_eq!(one.len(), 36);
        assert_eq!(&one[14..15], "4");
        assert!(matches!(&one[19..20], "8" | "9" | "a" | "b"));
    }
}
