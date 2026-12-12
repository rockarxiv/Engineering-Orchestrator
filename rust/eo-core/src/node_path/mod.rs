//! Node's `path` module, both flavours, ported line by line from Node v22.23.5's `lib/path.js`:
//! [`posix`] (`path.posix`) and [`win32`] (`path.win32`), each compiled on every platform, and
//! [`native`], the one `require("path")` hands a program on the platform this is built for
//! (win32 on Windows, posix everywhere else), as Electron's backend used it.
//!
//! Only the functions EO's ports call are here: `normalize`, `isAbsolute`, `join`, `resolve`,
//! `relative`, `dirname`, `basename`, `extname`, `sep` and `delimiter`. `parse`, `format`,
//! `toNamespacedPath` and `matchesGlob` are not.
//!
//! JavaScript indexes a string by UTF-16 code unit; these work on the bytes of the UTF-8 `&str`.
//! Every character the code inspects is ASCII (the separators, `:`, `.`, `?` and the drive
//! letters), and every place it cuts a string is next to one of them, so the two agree. Where Node
//! measures or cases a whole string (`basename`'s suffix length, `win32.relative`'s lowercasing,
//! a reserved device name's uppercasing, `win32.resolve`'s drive check), the port does it in UTF-16
//! as Node does. `fixture.mjs` beside this file records Node's own answers for several hundred
//! inputs into `fixture.json`, and the tests hold every function to them.

pub mod posix;
pub mod win32;

#[cfg(test)]
mod tests;

/// The `path` flavour of the platform this is built for, as Node's `require("path")` is:
/// [`win32`] on Windows, [`posix`] everywhere else.
#[cfg(windows)]
pub use win32 as native;

/// The `path` flavour of the platform this is built for, as Node's `require("path")` is:
/// [`win32`] on Windows, [`posix`] everywhere else.
#[cfg(not(windows))]
pub use posix as native;

const CHAR_DOT: u8 = b'.';
const CHAR_FORWARD_SLASH: u8 = b'/';
const CHAR_BACKWARD_SLASH: u8 = b'\\';
const CHAR_COLON: u8 = b':';

/// The byte at `index`, or 0 past the end: JavaScript's `charCodeAt` answers `NaN` there, and
/// like NUL, `NaN` is none of the characters the code compares against.
fn code_at(path: &str, index: usize) -> u8 {
    path.as_bytes().get(index).copied().unwrap_or(0)
}

/// `path.slice(start, end)` on byte offsets that fall on character boundaries: empty when `end`
/// is not past `start`, as JavaScript's `slice` is.
fn slice(path: &str, start: usize, end: usize) -> &str {
    if start >= end { "" } else { &path[start..end] }
}

/// The string's length in UTF-16 code units, JavaScript's `length`.
fn js_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text.slice(0, end)` in UTF-16 code units, a surrogate pair cut in half read as U+FFFD (which,
/// like the lone surrogate JavaScript keeps, matches nothing the callers compare it with).
fn js_prefix(text: &str, end: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(end).collect();
    String::from_utf16_lossy(&units)
}

/// Node's `isPathSeparator`: `/` or `\`.
fn is_path_separator(code: u8) -> bool {
    code == CHAR_FORWARD_SLASH || code == CHAR_BACKWARD_SLASH
}

/// Node's `isPosixPathSeparator`: `/`.
fn is_posix_path_separator(code: u8) -> bool {
    code == CHAR_FORWARD_SLASH
}

/// Node's `WINDOWS_RESERVED_NAMES`: the DOS device names, with the superscript digits Windows
/// also reads as COM and LPT ports.
#[rustfmt::skip]
const WINDOWS_RESERVED_NAMES: [&str; 28] = [
    "CON", "PRN", "AUX", "NUL",
    "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
    "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    "COM\u{b9}", "COM\u{b2}", "COM\u{b3}",
    "LPT\u{b9}", "LPT\u{b2}", "LPT\u{b3}",
];

/// Node's `isWindowsReservedName(path, colonIndex)`: whether what comes before the colon, upper
/// cased, is a DOS device name. `None` is a `colonIndex` of -1, which JavaScript's
/// `slice(0, -1)` reads as everything but the last code unit, so Node checks the path less its
/// last character; when that character is outside the BMP, what remains ends in half a surrogate
/// pair and names no device.
fn is_windows_reserved_name(path: &str, colon_index: Option<usize>) -> bool {
    let device_part = match colon_index {
        Some(index) => &path[..index],
        None => match path.chars().next_back() {
            None => "",
            Some(last) if last.len_utf16() == 1 => &path[..path.len() - last.len_utf8()],
            Some(_) => return false,
        },
    };
    let upper = device_part.to_uppercase();
    WINDOWS_RESERVED_NAMES.contains(&upper.as_str())
}

/// Node's `isWindowsDeviceRoot`: an ASCII letter, the only thing a drive can be named.
fn is_windows_device_root(code: u8) -> bool {
    code.is_ascii_uppercase() || code.is_ascii_lowercase()
}

/// Node's `normalizeString`: `.` and empty segments dropped and `..` taken back, joined with
/// `separator`, with no root and no trailing separator. `..` that climbs above the start is kept
/// when `allow_above_root`, and dropped otherwise.
fn normalize_string(
    path: &str,
    allow_above_root: bool,
    separator: u8,
    is_path_separator: fn(u8) -> bool,
) -> String {
    let separator_char = char::from(separator);
    let bytes = path.as_bytes();
    let mut res = String::new();
    let mut last_segment_length: usize = 0;
    let mut last_slash: isize = -1;
    let mut dots: i32 = 0;
    let mut code: u8 = 0;
    let mut i: usize = 0;
    while i <= bytes.len() {
        if i < bytes.len() {
            code = bytes[i];
        } else if is_path_separator(code) {
            break;
        } else {
            code = CHAR_FORWARD_SLASH;
        }

        if is_path_separator(code) {
            if last_slash == i as isize - 1 || dots == 1 {
                // NOOP
            } else if dots == 2 {
                let res_bytes = res.as_bytes();
                if res_bytes.len() < 2
                    || last_segment_length != 2
                    || res_bytes[res_bytes.len() - 1] != CHAR_DOT
                    || res_bytes[res_bytes.len() - 2] != CHAR_DOT
                {
                    if res.len() > 2 {
                        let last_slash_index =
                            res.len() as isize - last_segment_length as isize - 1;
                        if last_slash_index == -1 {
                            res.clear();
                            last_segment_length = 0;
                        } else {
                            res.truncate(last_slash_index as usize);
                            last_segment_length = match res.rfind(separator_char) {
                                Some(at) => res.len() - 1 - at,
                                None => res.len(),
                            };
                        }
                        last_slash = i as isize;
                        dots = 0;
                        i += 1;
                        continue;
                    } else if !res.is_empty() {
                        res.clear();
                        last_segment_length = 0;
                        last_slash = i as isize;
                        dots = 0;
                        i += 1;
                        continue;
                    }
                }
                if allow_above_root {
                    if !res.is_empty() {
                        res.push(separator_char);
                    }
                    res.push_str("..");
                    last_segment_length = 2;
                }
            } else {
                let segment = &path[(last_slash + 1) as usize..i];
                if !res.is_empty() {
                    res.push(separator_char);
                }
                res.push_str(segment);
                last_segment_length = (i as isize - last_slash - 1) as usize;
            }
            last_slash = i as isize;
            dots = 0;
        } else if code == CHAR_DOT && dots != -1 {
            dots += 1;
        } else {
            dots = -1;
        }
        i += 1;
    }
    res
}

/// Node's `basename(path, suffix)`, both flavours: the last segment, less `suffix` when it ends
/// with it and is not all of it. `start` is where the segment may begin (past a drive on win32),
/// and `is_separator` what ends one.
fn basename_impl<'a>(
    path: &'a str,
    suffix: &str,
    mut start: usize,
    is_separator: fn(u8) -> bool,
) -> &'a str {
    let bytes = path.as_bytes();
    let mut end: isize = -1;
    let mut matched_slash = true;

    // The suffix's length is compared in UTF-16 code units, as JavaScript measures it.
    if !suffix.is_empty() && js_length(suffix) <= js_length(path) {
        if suffix == path {
            return "";
        }
        let suffix_bytes = suffix.as_bytes();
        let mut ext_idx: isize = suffix_bytes.len() as isize - 1;
        let mut first_non_slash_end: isize = -1;
        let mut i = bytes.len() as isize - 1;
        while i >= start as isize {
            let code = bytes[i as usize];
            if is_separator(code) {
                // If we reached a path separator that was not part of a set of path separators
                // at the end of the string, stop now
                if !matched_slash {
                    start = (i + 1) as usize;
                    break;
                }
            } else {
                if first_non_slash_end == -1 {
                    // We saw the first non-path separator, remember this index in case we need
                    // it if the extension ends up not matching
                    matched_slash = false;
                    first_non_slash_end = i + 1;
                }
                if ext_idx >= 0 {
                    // Try to match the explicit extension
                    if code == suffix_bytes[ext_idx as usize] {
                        ext_idx -= 1;
                        if ext_idx == -1 {
                            // We matched the extension, so mark this as the end of our path
                            // component
                            end = i;
                        }
                    } else {
                        // Extension does not match, so our result is the entire path component
                        ext_idx = -1;
                        end = first_non_slash_end;
                    }
                }
            }
            i -= 1;
        }

        if start as isize == end {
            end = first_non_slash_end;
        } else if end == -1 {
            end = bytes.len() as isize;
        }
        return slice(path, start, end.max(0) as usize);
    }
    let mut i = bytes.len() as isize - 1;
    while i >= start as isize {
        if is_separator(bytes[i as usize]) {
            // If we reached a path separator that was not part of a set of path separators at
            // the end of the string, stop now
            if !matched_slash {
                start = (i + 1) as usize;
                break;
            }
        } else if end == -1 {
            // We saw the first non-path separator, mark this as the end of our path component
            matched_slash = false;
            end = i + 1;
        }
        i -= 1;
    }

    if end == -1 {
        return "";
    }
    slice(path, start, end as usize)
}

/// Node's `extname(path)`, both flavours: from the last `.` of the last segment to its end,
/// unless that dot begins the segment or the segment is `..`. `start` is where the segment may
/// begin (past a drive on win32), and `is_separator` what ends one.
fn extname_impl(path: &str, start: usize, is_separator: fn(u8) -> bool) -> &str {
    let bytes = path.as_bytes();
    let mut start_dot: isize = -1;
    let mut start_part: isize = start as isize;
    let mut end: isize = -1;
    let mut matched_slash = true;
    // Track the state of characters (if any) we see before our first dot and after any path
    // separator we find
    let mut pre_dot_state: i32 = 0;
    let mut i = bytes.len() as isize - 1;
    while i >= start as isize {
        let code = bytes[i as usize];
        if is_separator(code) {
            // If we reached a path separator that was not part of a set of path separators at
            // the end of the string, stop now
            if !matched_slash {
                start_part = i + 1;
                break;
            }
            i -= 1;
            continue;
        }
        if end == -1 {
            // We saw the first non-path separator, mark this as the end of our extension
            matched_slash = false;
            end = i + 1;
        }
        if code == CHAR_DOT {
            // If this is our first dot, mark it as the start of our extension
            if start_dot == -1 {
                start_dot = i;
            } else if pre_dot_state != 1 {
                pre_dot_state = 1;
            }
        } else if start_dot != -1 {
            // We saw a non-dot and non-path separator before our dot, so we should have a good
            // chance at having a non-empty extension
            pre_dot_state = -1;
        }
        i -= 1;
    }

    if start_dot == -1
        || end == -1
        // We saw a non-dot character immediately before the dot
        || pre_dot_state == 0
        // The (right-most) trimmed path component is exactly '..'
        || (pre_dot_state == 1 && start_dot == end - 1 && start_dot == start_part + 1)
    {
        return "";
    }
    slice(path, start_dot as usize, end as usize)
}

/// The process's working directory as Node's `process.cwd()` gives it, or empty when it cannot
/// be read. Node throws there; the empty string takes the path Node's own code keeps for "when
/// process.cwd() fails", leaving the result relative.
fn process_cwd() -> String {
    std::env::current_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default()
}
