//! Node v22.23.5's `path.posix`: paths separated by `/` only, absolute when they start with one.

use super::{
    CHAR_FORWARD_SLASH, basename_impl, code_at, extname_impl, is_posix_path_separator,
    normalize_string, slice,
};

/// The segment separator, Node v22.23.5's `path.posix.sep`.
pub const SEP: &str = "/";

/// The separator between entries of a `PATH`-like list, Node v22.23.5's `path.posix.delimiter`.
pub const DELIMITER: &str = ":";

/// The working directory as Node's `posixCwd` reads it: `process.cwd()` itself, or on Windows
/// with its backslashes turned to `/` and the drive cut off.
fn posix_cwd() -> String {
    let cwd = super::process_cwd();
    if cfg!(windows) {
        let cwd = cwd.replace('\\', "/");
        match cwd.find('/') {
            Some(at) => cwd[at..].to_owned(),
            // `slice(-1)`: the last character alone.
            None => cwd
                .chars()
                .next_back()
                .map(String::from)
                .unwrap_or_default(),
        }
    } else {
        cwd
    }
}

/// An absolute path made from `paths`, right to left until one is absolute, then on top of the
/// working directory if none was, normalized and without a trailing `/`: Node v22.23.5's
/// `path.posix.resolve(...paths)`.
pub fn resolve(paths: &[&str]) -> String {
    resolve_in(paths, &posix_cwd)
}

/// [`resolve`], with the working directory read from `cwd` (what Node's `posixCwd()` answers).
pub(super) fn resolve_in(args: &[&str], cwd: &dyn Fn() -> String) -> String {
    if args.is_empty() || (args.len() == 1 && (args[0].is_empty() || args[0] == ".")) {
        let cwd = cwd();
        if code_at(&cwd, 0) == CHAR_FORWARD_SLASH {
            return cwd;
        }
    }
    let mut resolved_path = String::new();
    let mut resolved_absolute = false;

    for path in args.iter().rev() {
        if resolved_absolute {
            break;
        }
        // Skip empty entries
        if path.is_empty() {
            continue;
        }

        resolved_path = format!("{path}/{resolved_path}");
        resolved_absolute = code_at(path, 0) == CHAR_FORWARD_SLASH;
    }

    if !resolved_absolute {
        let cwd = cwd();
        resolved_path = format!("{cwd}/{resolved_path}");
        resolved_absolute = code_at(&cwd, 0) == CHAR_FORWARD_SLASH;
    }

    // At this point the path should be resolved to a full absolute path, but handle relative
    // paths to be safe (might happen when process.cwd() fails)

    // Normalize the path
    let resolved_path = normalize_string(
        &resolved_path,
        !resolved_absolute,
        b'/',
        is_posix_path_separator,
    );

    if resolved_absolute {
        return format!("/{resolved_path}");
    }
    if resolved_path.is_empty() {
        ".".to_owned()
    } else {
        resolved_path
    }
}

/// `path` with `.` and repeated `/` dropped and `..` taken back where it can be, keeping a
/// leading and a trailing `/`; `.` for nothing: Node v22.23.5's `path.posix.normalize(path)`.
pub fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }

    let is_absolute = code_at(path, 0) == CHAR_FORWARD_SLASH;
    let trailing_separator = code_at(path, path.len() - 1) == CHAR_FORWARD_SLASH;

    // Normalize the path
    let mut path = normalize_string(path, !is_absolute, b'/', is_posix_path_separator);

    if path.is_empty() {
        if is_absolute {
            return "/".to_owned();
        }
        return if trailing_separator { "./" } else { "." }.to_owned();
    }
    if trailing_separator {
        path.push('/');
    }

    if is_absolute {
        format!("/{path}")
    } else {
        path
    }
}

/// Whether `path` starts with `/`: Node v22.23.5's `path.posix.isAbsolute(path)`.
pub fn is_absolute(path: &str) -> bool {
    !path.is_empty() && code_at(path, 0) == CHAR_FORWARD_SLASH
}

/// The non-empty `paths` joined with `/` and normalized; `.` when there are none: Node
/// v22.23.5's `path.posix.join(...paths)`.
pub fn join(paths: &[&str]) -> String {
    let parts: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|arg| !arg.is_empty())
        .collect();
    if parts.is_empty() {
        return ".".to_owned();
    }
    normalize(&parts.join("/"))
}

/// The path that leads from `from` to `to`, both resolved first; empty when they are the same
/// place: Node v22.23.5's `path.posix.relative(from, to)`.
pub fn relative(from: &str, to: &str) -> String {
    relative_in(from, to, &posix_cwd)
}

/// [`relative`], with the working directory read from `cwd`.
pub(super) fn relative_in(from: &str, to: &str, cwd: &dyn Fn() -> String) -> String {
    if from == to {
        return String::new();
    }

    // Trim leading forward slashes.
    let from = resolve_in(&[from], cwd);
    let to = resolve_in(&[to], cwd);

    if from == to {
        return String::new();
    }

    let from_start: usize = 1;
    let from_end = from.len();
    let from_len = from_end as isize - from_start as isize;
    let to_start: usize = 1;
    let to_len = to.len() as isize - to_start as isize;

    // Compare paths to find the longest common path from root
    let length = from_len.min(to_len).max(0) as usize;
    let mut last_common_sep: isize = -1;
    let mut i: usize = 0;
    while i < length {
        let from_code = code_at(&from, from_start + i);
        if from_code != code_at(&to, to_start + i) {
            break;
        } else if from_code == CHAR_FORWARD_SLASH {
            last_common_sep = i as isize;
        }
        i += 1;
    }
    if i == length {
        if to_len > length as isize {
            if code_at(&to, to_start + i) == CHAR_FORWARD_SLASH {
                // We get here if `from` is the exact base path for `to`.
                // For example: from='/foo/bar'; to='/foo/bar/baz'
                return slice(&to, to_start + i + 1, to.len()).to_owned();
            }
            if i == 0 {
                // We get here if `from` is the root
                // For example: from='/'; to='/foo'
                return slice(&to, to_start + i, to.len()).to_owned();
            }
        } else if from_len > length as isize {
            if code_at(&from, from_start + i) == CHAR_FORWARD_SLASH {
                // We get here if `to` is the exact base path for `from`.
                // For example: from='/foo/bar/baz'; to='/foo/bar'
                last_common_sep = i as isize;
            } else if i == 0 {
                // We get here if `to` is the root.
                // For example: from='/foo/bar'; to='/'
                last_common_sep = 0;
            }
        }
    }

    let mut out = String::new();
    // Generate the relative path based on the path difference between `to` and `from`.
    let mut i = (from_start as isize + last_common_sep + 1) as usize;
    while i <= from_end {
        if i == from_end || code_at(&from, i) == CHAR_FORWARD_SLASH {
            out.push_str(if out.is_empty() { ".." } else { "/.." });
        }
        i += 1;
    }

    // Lastly, append the rest of the destination (`to`) path that comes after the common path
    // parts.
    let rest_start = (to_start as isize + last_common_sep).max(0) as usize;
    format!("{out}{}", slice(&to, rest_start, to.len()))
}

/// Everything before the last segment of `path`, trailing `/` aside; `.` when there is no
/// directory part, `/` for the root: Node v22.23.5's `path.posix.dirname(path)`.
pub fn dirname(path: &str) -> &str {
    if path.is_empty() {
        return ".";
    }
    let bytes = path.as_bytes();
    let has_root = bytes[0] == CHAR_FORWARD_SLASH;
    let mut end: usize = 0;
    let mut found = false;
    let mut matched_slash = true;
    let mut i = bytes.len() - 1;
    while i >= 1 {
        if bytes[i] == CHAR_FORWARD_SLASH {
            if !matched_slash {
                end = i;
                found = true;
                break;
            }
        } else {
            // We saw the first non-path separator
            matched_slash = false;
        }
        i -= 1;
    }

    if !found {
        return if has_root { "/" } else { "." };
    }
    if has_root && end == 1 {
        return "//";
    }
    slice(path, 0, end)
}

/// The last segment of `path`, trailing `/` aside: Node v22.23.5's `path.posix.basename(path)`.
pub fn basename(path: &str) -> &str {
    basename_impl(path, "", 0, is_posix_path_separator)
}

/// The last segment of `path` less `suffix`, when it ends with it and is not all of it: Node
/// v22.23.5's `path.posix.basename(path, suffix)`.
pub fn basename_with_suffix<'a>(path: &'a str, suffix: &str) -> &'a str {
    basename_impl(path, suffix, 0, is_posix_path_separator)
}

/// The last segment's extension, from its last `.`, or empty when it has none (a leading dot
/// does not count): Node v22.23.5's `path.posix.extname(path)`.
pub fn extname(path: &str) -> &str {
    extname_impl(path, 0, is_posix_path_separator)
}
