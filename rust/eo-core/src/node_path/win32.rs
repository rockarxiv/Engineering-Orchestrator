//! Node v22.23.5's `path.win32`: paths separated by `\` or `/`, rooted at a drive (`C:\`), a UNC
//! share (`\\server\share\`), a device namespace (`\\.\`, `\\?\`) or the current drive's root
//! (`\`), with drive-relative paths (`C:foo`) and DOS device names (`CON`, `COM1:`) besides.

use super::{
    CHAR_BACKWARD_SLASH, CHAR_COLON, basename_impl, code_at, extname_impl, is_path_separator,
    is_posix_path_separator, is_windows_device_root, is_windows_reserved_name, js_prefix,
    normalize_string, slice,
};

/// The segment separator, Node v22.23.5's `path.win32.sep`.
pub const SEP: &str = "\\";

/// The separator between entries of a `PATH`-like list, Node v22.23.5's `path.win32.delimiter`.
pub const DELIMITER: &str = ";";

/// What `resolve` reads from the process: the working directory (`process.cwd()`), a drive's own
/// working directory (the hidden `=C:` variables, `process.env`), and whether this is Windows
/// (Node's `isWindows`).
pub(super) struct Process<'a> {
    pub cwd: &'a dyn Fn() -> String,
    pub env: &'a dyn Fn(&str) -> Option<String>,
    pub is_windows: bool,
}

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

const PROCESS: Process<'static> = Process {
    cwd: &super::process_cwd,
    env: &env_var,
    is_windows: cfg!(windows),
};

/// An absolute path made from `paths`, right to left until one is absolute on a known drive or
/// share, then on top of that drive's working directory (Windows keeps one per drive, in the
/// `=C:` environment variables) or the process's, normalized with `\`: Node v22.23.5's
/// `path.win32.resolve(...paths)`.
pub fn resolve(paths: &[&str]) -> String {
    resolve_in(paths, &PROCESS)
}

/// [`resolve`], reading the working directories from `process`.
pub(super) fn resolve_in(args: &[&str], process: &Process<'_>) -> String {
    let mut resolved_device = String::new();
    let mut resolved_tail = String::new();
    let mut resolved_absolute = false;

    let mut i = args.len() as isize - 1;
    while i >= -1 {
        let path: String = if i >= 0 {
            let arg = args[i as usize];
            // Skip empty entries
            if arg.is_empty() {
                i -= 1;
                continue;
            }
            arg.to_owned()
        } else if resolved_device.is_empty() {
            let cwd = (process.cwd)();
            // Fast path for current directory
            if args.is_empty()
                || ((args.len() == 1 && (args[0].is_empty() || args[0] == "."))
                    && is_path_separator(code_at(&cwd, 0)))
            {
                if !process.is_windows {
                    return cwd.replace('/', "\\");
                }
                return cwd;
            }
            cwd
        } else {
            // Windows has the concept of drive-specific current working directories. If we've
            // resolved a drive letter but not yet an absolute path, get cwd for that drive, or
            // the process cwd if the drive cwd is not available. We're sure the device is not a
            // UNC path at this points, because UNC paths are always absolute.
            let drive_cwd = (process.env)(&format!("={resolved_device}"))
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| (process.cwd)());

            // Verify that a cwd was found and that it actually points to our drive. If not,
            // default to the drive's root. (Both offsets in UTF-16 code units, as Node counts
            // them: a cwd can start with a character that is not ASCII yet lowercases to one.)
            if js_prefix(&drive_cwd, 2).to_lowercase() != resolved_device.to_lowercase()
                && drive_cwd.encode_utf16().nth(2) == Some(u16::from(CHAR_BACKWARD_SLASH))
            {
                format!("{resolved_device}\\")
            } else {
                drive_cwd
            }
        };

        let len = path.len();
        let mut root_end: usize = 0;
        let mut device = String::new();
        let mut is_absolute = false;
        let code = code_at(&path, 0);

        // Try to match a root
        if len == 1 {
            if is_path_separator(code) {
                // `path` contains just a path separator
                root_end = 1;
                is_absolute = true;
            }
        } else if is_path_separator(code) {
            // Possible UNC root

            // If we started with a separator, we know we at least have an absolute path of some
            // kind (UNC or otherwise)
            is_absolute = true;

            if is_path_separator(code_at(&path, 1)) {
                // Matched double path separator at beginning
                let mut j: usize = 2;
                let mut last = j;
                // Match 1 or more non-path separators
                while j < len && !is_path_separator(code_at(&path, j)) {
                    j += 1;
                }
                if j < len && j != last {
                    let first_part = &path[last..j];
                    // Matched!
                    last = j;
                    // Match 1 or more path separators
                    while j < len && is_path_separator(code_at(&path, j)) {
                        j += 1;
                    }
                    if j < len && j != last {
                        // Matched!
                        last = j;
                        // Match 1 or more non-path separators
                        while j < len && !is_path_separator(code_at(&path, j)) {
                            j += 1;
                        }
                        if j == len || j != last {
                            if first_part != "." && first_part != "?" {
                                // We matched a UNC root
                                device = format!("\\\\{first_part}\\{}", &path[last..j]);
                                root_end = j;
                            } else {
                                // We matched a device root (e.g. \\\\.\\PHYSICALDRIVE0)
                                device = format!("\\\\{first_part}");
                                root_end = 4;
                            }
                        }
                    }
                }
            } else {
                root_end = 1;
            }
        } else if is_windows_device_root(code) && code_at(&path, 1) == CHAR_COLON {
            // Possible device root
            device = path[..2].to_owned();
            root_end = 2;
            if len > 2 && is_path_separator(code_at(&path, 2)) {
                // Treat separator following drive name as an absolute path indicator
                is_absolute = true;
                root_end = 3;
            }
        }

        if !device.is_empty() {
            if !resolved_device.is_empty() {
                if device.to_lowercase() != resolved_device.to_lowercase() {
                    // This path points to another device so it is not applicable
                    i -= 1;
                    continue;
                }
            } else {
                resolved_device = device;
            }
        }

        if resolved_absolute {
            if !resolved_device.is_empty() {
                break;
            }
        } else {
            resolved_tail = format!("{}\\{resolved_tail}", slice(&path, root_end, len));
            resolved_absolute = is_absolute;
            if is_absolute && !resolved_device.is_empty() {
                break;
            }
        }
        i -= 1;
    }

    // At this point the path should be resolved to a full absolute path, but handle relative
    // paths to be safe (might happen when process.cwd() fails)

    // Normalize the tail path
    let resolved_tail =
        normalize_string(&resolved_tail, !resolved_absolute, b'\\', is_path_separator);

    if resolved_absolute {
        return format!("{resolved_device}\\{resolved_tail}");
    }
    let joined = format!("{resolved_device}{resolved_tail}");
    if joined.is_empty() {
        ".".to_owned()
    } else {
        joined
    }
}

/// `path` with `/` turned to `\`, `.` and repeated separators dropped and `..` taken back where
/// it can be, its root (drive, share, device) kept and a trailing separator too; `.` for
/// nothing, and `.\` before what Windows would otherwise read as a drive or a device: Node
/// v22.23.5's `path.win32.normalize(path)`.
pub fn normalize(path: &str) -> String {
    let len = path.len();
    if len == 0 {
        return ".".to_owned();
    }
    let mut root_end: usize = 0;
    let mut device: Option<String> = None;
    let mut is_absolute = false;
    let code = code_at(path, 0);

    // Try to match a root
    if len == 1 {
        // `path` contains just a single char, exit early to avoid unnecessary work
        return if is_posix_path_separator(code) {
            "\\".to_owned()
        } else {
            path.to_owned()
        };
    }
    if is_path_separator(code) {
        // Possible UNC root

        // If we started with a separator, we know we at least have an absolute path of some
        // kind (UNC or otherwise)
        is_absolute = true;

        if is_path_separator(code_at(path, 1)) {
            // Matched double path separator at beginning
            let mut j: usize = 2;
            let mut last = j;
            // Match 1 or more non-path separators
            while j < len && !is_path_separator(code_at(path, j)) {
                j += 1;
            }
            if j < len && j != last {
                let first_part = &path[last..j];
                // Matched!
                last = j;
                // Match 1 or more path separators
                while j < len && is_path_separator(code_at(path, j)) {
                    j += 1;
                }
                if j < len && j != last {
                    // Matched!
                    last = j;
                    // Match 1 or more non-path separators
                    while j < len && !is_path_separator(code_at(path, j)) {
                        j += 1;
                    }
                    if j == len || j != last {
                        if first_part == "." || first_part == "?" {
                            // We matched a device root (e.g. \\\\.\\PHYSICALDRIVE0)
                            device = Some(format!("\\\\{first_part}"));
                            root_end = 4;
                            // Special case: handle \\?\COM1: or similar reserved device paths
                            let possible_end = path.find(':').map_or(0, |colon| colon + 1);
                            let possible_device = slice(path, 4, possible_end);
                            let colon_index = possible_device.len().checked_sub(1);
                            if is_windows_reserved_name(possible_device, colon_index) {
                                device = Some(format!("\\\\?\\{possible_device}"));
                                root_end = 4 + possible_device.len();
                            }
                        } else if j == len {
                            // We matched a UNC root only
                            // Return the normalized version of the UNC root since there is
                            // nothing left to process
                            return format!("\\\\{first_part}\\{}\\", &path[last..]);
                        } else {
                            // We matched a UNC root with leftovers
                            device = Some(format!("\\\\{first_part}\\{}", &path[last..j]));
                            root_end = j;
                        }
                    }
                }
            }
        } else {
            root_end = 1;
        }
    } else if let Some(colon_index) = path.find(':').filter(|&colon| colon > 0) {
        if is_windows_device_root(code) && colon_index == 1 {
            device = Some(path[..2].to_owned());
            root_end = 2;
            if len > 2 && is_path_separator(code_at(path, 2)) {
                is_absolute = true;
                root_end = 3;
            }
        } else if is_windows_reserved_name(path, Some(colon_index)) {
            device = Some(path[..=colon_index].to_owned());
            root_end = colon_index + 1;
        }
    }

    let mut tail = if root_end < len {
        normalize_string(&path[root_end..], !is_absolute, b'\\', is_path_separator)
    } else {
        String::new()
    };
    if tail.is_empty() && !is_absolute {
        tail = ".".to_owned();
    }
    if !tail.is_empty() && is_path_separator(code_at(path, len - 1)) {
        tail.push('\\');
    }
    if !is_absolute && device.is_none() && path.contains(':') {
        // If the original path was not absolute and if we have not been able to resolve it
        // relative to a particular device, we need to ensure that the `tail` has not become
        // something that Windows might interpret as an absolute path. See CVE-2024-36139.
        if tail.len() >= 2
            && is_windows_device_root(code_at(&tail, 0))
            && code_at(&tail, 1) == CHAR_COLON
        {
            return format!(".\\{tail}");
        }
        let mut index = path.find(':');
        while let Some(at) = index {
            if at == len - 1 || is_path_separator(code_at(path, at + 1)) {
                return format!(".\\{tail}");
            }
            index = path[at + 1..].find(':').map(|next| next + at + 1);
        }
    }
    let colon_index = path.find(':');
    if is_windows_reserved_name(path, colon_index) {
        return format!(".\\{}{tail}", device.unwrap_or_default());
    }
    match device {
        None if is_absolute => format!("\\{tail}"),
        None => tail,
        Some(device) if is_absolute => format!("{device}\\{tail}"),
        Some(device) => format!("{device}{tail}"),
    }
}

/// Whether `path` starts with a separator or a drive and a separator (`C:\`, not `C:` or
/// `C:foo`): Node v22.23.5's `path.win32.isAbsolute(path)`.
pub fn is_absolute(path: &str) -> bool {
    let len = path.len();
    if len == 0 {
        return false;
    }

    let code = code_at(path, 0);
    is_path_separator(code)
        // Possible device root
        || (len > 2
            && is_windows_device_root(code)
            && code_at(path, 1) == CHAR_COLON
            && is_path_separator(code_at(path, 2)))
}

/// The non-empty `paths` joined with `\` and normalized, a leading `\\` kept only when the first
/// part plainly names a UNC share, and left unnormalized (bar `/` turned to `\`) when a part
/// names a DOS device; `.` when there are none: Node v22.23.5's `path.win32.join(...paths)`.
pub fn join(paths: &[&str]) -> String {
    let parts: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|arg| !arg.is_empty())
        .collect();
    if parts.is_empty() {
        return ".".to_owned();
    }

    let first_part = parts[0];
    let mut joined = parts.join("\\");

    // Make sure that the joined path doesn't start with two slashes, because normalize() will
    // mistake it for a UNC path then.
    //
    // This step is skipped when it is very clear that the user actually intended to point at a
    // UNC path. This is assumed when the first non-empty string arguments starts with exactly
    // two slashes followed by at least one more non-slash character.
    //
    // Note that for normalize() to treat a path as a UNC path it needs to have at least 2
    // components, so we don't filter for that here. This means that the user can use join to
    // construct UNC paths from a server name and a share name; for example:
    //   path.join('//server', 'share') -> '\\\\server\\share\\')
    let mut needs_replace = true;
    let mut slash_count: usize = 0;
    if is_path_separator(code_at(first_part, 0)) {
        slash_count += 1;
        let first_len = first_part.len();
        if first_len > 1 && is_path_separator(code_at(first_part, 1)) {
            slash_count += 1;
            if first_len > 2 {
                if is_path_separator(code_at(first_part, 2)) {
                    slash_count += 1;
                } else {
                    // We matched a UNC path in the first part
                    needs_replace = false;
                }
            }
        }
    }
    if needs_replace {
        // Find any more consecutive slashes we need to replace
        while slash_count < joined.len() && is_path_separator(code_at(&joined, slash_count)) {
            slash_count += 1;
        }

        // Replace the slashes if needed
        if slash_count >= 2 {
            joined = format!("\\{}", &joined[slash_count..]);
        }
    }

    // Skip normalization when reserved device names are present
    let has_reserved_name = joined
        .split('\\')
        .filter(|part| !part.is_empty())
        .any(|part| {
            let colon_index = part.find(':');
            colon_index.is_some() && is_windows_reserved_name(part, colon_index)
        });
    if has_reserved_name {
        // Replace forward slashes with backslashes
        return joined.replace('/', "\\");
    }

    normalize(&joined)
}

/// The path that leads from `from` to `to`, both resolved first and compared without regard to
/// case; `to` itself when they share no root (another drive or share), and empty when they are
/// the same place: Node v22.23.5's `path.win32.relative(from, to)`.
pub fn relative(from: &str, to: &str) -> String {
    relative_in(from, to, &PROCESS)
}

/// [`relative`], reading the working directories from `process`.
///
/// Node compares the lowercased paths by UTF-16 code unit and cuts the originals at the same
/// offsets, so this does too: lowercasing keeps a path's length in UTF-16 here (the branch is
/// only taken when it does) but not always in UTF-8 (`Ⱥ` is two bytes, `ⱥ` three).
pub(super) fn relative_in(from: &str, to: &str, process: &Process<'_>) -> String {
    const BACKSLASH: u16 = CHAR_BACKWARD_SLASH as u16;

    if from == to {
        return String::new();
    }

    let from_orig = resolve_in(&[from], process);
    let to_orig = resolve_in(&[to], process);

    if from_orig == to_orig {
        return String::new();
    }

    let from_lower = from_orig.to_lowercase();
    let to_lower = to_orig.to_lowercase();

    if from_lower == to_lower {
        return String::new();
    }

    let from_orig_units: Vec<u16> = from_orig.encode_utf16().collect();
    let to_orig_units: Vec<u16> = to_orig.encode_utf16().collect();
    let from: Vec<u16> = from_lower.encode_utf16().collect();
    let to: Vec<u16> = to_lower.encode_utf16().collect();

    if from_orig_units.len() != from.len() || to_orig_units.len() != to.len() {
        let mut from_split: Vec<&str> = from_orig.split('\\').collect();
        let mut to_split: Vec<&str> = to_orig.split('\\').collect();
        if from_split.last() == Some(&"") {
            from_split.pop();
        }
        if to_split.last() == Some(&"") {
            to_split.pop();
        }

        let from_len = from_split.len();
        let to_len = to_split.len();
        let length = from_len.min(to_len);

        let mut i = 0;
        while i < length {
            if from_split[i].to_lowercase() != to_split[i].to_lowercase() {
                break;
            }
            i += 1;
        }

        if i == 0 {
            return to_orig;
        } else if i == length {
            if to_len > length {
                return to_split[i..].join("\\");
            }
            if from_len > length {
                return format!("{}..", "..\\".repeat(from_len - 1 - i));
            }
            return String::new();
        }

        return format!(
            "{}{}",
            "..\\".repeat(from_len - i),
            to_split[i..].join("\\")
        );
    }

    let unit_at = |units: &[u16], index: usize| units.get(index).copied();
    let units_slice = |units: &[u16], start: usize, end: usize| {
        if start >= end {
            String::new()
        } else {
            String::from_utf16_lossy(&units[start..end.min(units.len())])
        }
    };

    // Trim any leading backslashes
    let mut from_start: usize = 0;
    while from_start < from.len() && from[from_start] == BACKSLASH {
        from_start += 1;
    }
    // Trim trailing backslashes (applicable to UNC paths only)
    let mut from_end = from.len();
    while from_end as isize - 1 > from_start as isize && from[from_end - 1] == BACKSLASH {
        from_end -= 1;
    }
    let from_len = from_end as isize - from_start as isize;

    // Trim any leading backslashes
    let mut to_start: usize = 0;
    while to_start < to.len() && to[to_start] == BACKSLASH {
        to_start += 1;
    }
    // Trim trailing backslashes (applicable to UNC paths only)
    let mut to_end = to.len();
    while to_end as isize - 1 > to_start as isize && to[to_end - 1] == BACKSLASH {
        to_end -= 1;
    }
    let to_len = to_end as isize - to_start as isize;

    // Compare paths to find the longest common path from root
    let length = from_len.min(to_len).max(0) as usize;
    let mut last_common_sep: isize = -1;
    let mut i: usize = 0;
    while i < length {
        let from_code = unit_at(&from, from_start + i);
        if from_code != unit_at(&to, to_start + i) {
            break;
        } else if from_code == Some(BACKSLASH) {
            last_common_sep = i as isize;
        }
        i += 1;
    }

    // We found a mismatch before the first common path separator was seen, so return the
    // original `to`.
    if i != length {
        if last_common_sep == -1 {
            return to_orig;
        }
    } else {
        if to_len > length as isize {
            if unit_at(&to, to_start + i) == Some(BACKSLASH) {
                // We get here if `from` is the exact base path for `to`.
                // For example: from='C:\\foo\\bar'; to='C:\\foo\\bar\\baz'
                return units_slice(&to_orig_units, to_start + i + 1, to_orig_units.len());
            }
            if i == 2 {
                // We get here if `from` is the device root.
                // For example: from='C:\\'; to='C:\\foo'
                return units_slice(&to_orig_units, to_start + i, to_orig_units.len());
            }
        }
        if from_len > length as isize {
            if unit_at(&from, from_start + i) == Some(BACKSLASH) {
                // We get here if `to` is the exact base path for `from`.
                // For example: from='C:\\foo\\bar'; to='C:\\foo'
                last_common_sep = i as isize;
            } else if i == 2 {
                // We get here if `to` is the device root.
                // For example: from='C:\\foo\\bar'; to='C:\\'
                last_common_sep = 3;
            }
        }
        if last_common_sep == -1 {
            last_common_sep = 0;
        }
    }

    let mut out = String::new();
    // Generate the relative path based on the path difference between `to` and `from`
    let mut i = (from_start as isize + last_common_sep + 1) as usize;
    while i <= from_end {
        if i == from_end || unit_at(&from, i) == Some(BACKSLASH) {
            out.push_str(if out.is_empty() { ".." } else { "\\.." });
        }
        i += 1;
    }

    // `last_common_sep` is never below 0 here: a -1 either returned above or became 0.
    let mut to_start = to_start + last_common_sep.max(0) as usize;

    // Lastly, append the rest of the destination (`to`) path that comes after the common path
    // parts
    if !out.is_empty() {
        return format!("{out}{}", units_slice(&to_orig_units, to_start, to_end));
    }

    if unit_at(&to_orig_units, to_start) == Some(BACKSLASH) {
        to_start += 1;
    }
    units_slice(&to_orig_units, to_start, to_end)
}

/// Everything before the last segment of `path`, trailing separators aside, its root (drive,
/// share) kept whole; `.` when there is no directory part: Node v22.23.5's
/// `path.win32.dirname(path)`.
pub fn dirname(path: &str) -> &str {
    let len = path.len();
    if len == 0 {
        return ".";
    }
    let mut root_end: isize = -1;
    let mut offset: usize = 0;
    let code = code_at(path, 0);

    if len == 1 {
        // `path` contains just a path separator, exit early to avoid unnecessary work or a dot.
        return if is_path_separator(code) { path } else { "." };
    }

    // Try to match a root
    if is_path_separator(code) {
        // Possible UNC root

        root_end = 1;
        offset = 1;

        if is_path_separator(code_at(path, 1)) {
            // Matched double path separator at beginning
            let mut j: usize = 2;
            let mut last = j;
            // Match 1 or more non-path separators
            while j < len && !is_path_separator(code_at(path, j)) {
                j += 1;
            }
            if j < len && j != last {
                // Matched!
                last = j;
                // Match 1 or more path separators
                while j < len && is_path_separator(code_at(path, j)) {
                    j += 1;
                }
                if j < len && j != last {
                    // Matched!
                    last = j;
                    // Match 1 or more non-path separators
                    while j < len && !is_path_separator(code_at(path, j)) {
                        j += 1;
                    }
                    if j == len {
                        // We matched a UNC root only
                        return path;
                    }
                    if j != last {
                        // We matched a UNC root with leftovers

                        // Offset by 1 to include the separator after the UNC root to treat it
                        // as a "normal root" on top of a (UNC) root
                        root_end = j as isize + 1;
                        offset = j + 1;
                    }
                }
            }
        }
    // Possible device root
    } else if is_windows_device_root(code) && code_at(path, 1) == CHAR_COLON {
        root_end = if len > 2 && is_path_separator(code_at(path, 2)) {
            3
        } else {
            2
        };
        offset = root_end as usize;
    }

    let mut end: isize = -1;
    let mut matched_slash = true;
    let mut i = len as isize - 1;
    while i >= offset as isize {
        if is_path_separator(code_at(path, i as usize)) {
            if !matched_slash {
                end = i;
                break;
            }
        } else {
            // We saw the first non-path separator
            matched_slash = false;
        }
        i -= 1;
    }

    if end == -1 {
        if root_end == -1 {
            return ".";
        }

        end = root_end;
    }
    slice(path, 0, end as usize)
}

/// The start of the last segment's search: past a drive (`C:`), so that `C:\` has no last
/// segment rather than a separator to trim.
fn past_drive(path: &str) -> usize {
    if path.len() >= 2 && is_windows_device_root(code_at(path, 0)) && code_at(path, 1) == CHAR_COLON
    {
        2
    } else {
        0
    }
}

/// The last segment of `path`, trailing separators aside, a drive never part of it: Node
/// v22.23.5's `path.win32.basename(path)`.
pub fn basename(path: &str) -> &str {
    basename_impl(path, "", past_drive(path), is_path_separator)
}

/// The last segment of `path` less `suffix` (compared with its case), when it ends with it and
/// is not all of it: Node v22.23.5's `path.win32.basename(path, suffix)`.
pub fn basename_with_suffix<'a>(path: &'a str, suffix: &str) -> &'a str {
    basename_impl(path, suffix, past_drive(path), is_path_separator)
}

/// The last segment's extension, from its last `.`, or empty when it has none (a leading dot
/// does not count), a drive never part of it: Node v22.23.5's `path.win32.extname(path)`.
pub fn extname(path: &str) -> &str {
    extname_impl(path, past_drive(path), is_path_separator)
}
