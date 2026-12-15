//! The parts of a Windows launch that are only bytes, kept apart from the system calls so they
//! are tested on every OS: the C runtime's inheritance block, the command line, the environment
//! block and the search for the program. Strings are UTF-16 code units, as Windows takes them;
//! the caller encodes an `OsStr` with `encode_wide`, a test with `str::encode_utf16`.
//!
//! Each follows the code it is named after: libuv's `src/win/process-stdio.c` and
//! `src/win/process.c` (what Node's `child_process.spawn` runs), or, for the command line, the
//! standard library's `library/std/src/sys/args/windows.rs`.

use std::io;

/// The C runtime's flags for a descriptor it inherits (libuv's `process-stdio.c`, copied there
/// from the CRT's `internal_lowio.h`): the descriptor is open (`FOPEN`) and is a pipe (`FPIPE`).
const FOPEN: u8 = 0x01;
const FPIPE: u8 = 0x08;

/// The most descriptors the block can carry: libuv's `uv__stdio_create` refuses more than 255.
const MOST: usize = 255;

/// `STARTUPINFOW.lpReserved2` for a child whose descriptor `n` is `handles[n]`, every one a pipe,
/// laid out as libuv's `uv__stdio_create` lays it out and the C runtime's
/// `initialize_inherited_file_handles_nolock` reads it back at the child's start:
///
/// ```text
/// int           number_of_fds                  (CHILD_STDIO_COUNT)
/// unsigned char crt_flags[number_of_fds]       (CHILD_STDIO_CRT_FLAGS: FOPEN | FPIPE for a pipe)
/// HANDLE        os_handle[number_of_fds]       (CHILD_STDIO_HANDLE: unaligned, native order)
/// ```
///
/// so `sizeof(int) + count + sizeof(HANDLE) * count` bytes (`CHILD_STDIO_SIZE`). `handle_bytes`
/// is `sizeof(HANDLE)` (8 on 64-bit Windows, 4 on 32-bit), passed in so both are tested here.
/// Every value is little-endian, as every Windows target is. Fewer than three descriptors is
/// refused rather than padded: a caller here always has stdin, stdout and stderr.
pub fn crt_inheritance_block(handles: &[u64], handle_bytes: usize) -> io::Result<Vec<u8>> {
    if handles.len() < 3 || handles.len() > MOST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a child is given between 3 and 255 descriptors",
        ));
    }
    if handle_bytes != 4 && handle_bytes != 8 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a handle is 4 or 8 bytes",
        ));
    }
    let count = u32::try_from(handles.len()).unwrap_or(u32::MAX);
    let mut block = Vec::with_capacity(4 + handles.len() * (1 + handle_bytes));
    block.extend_from_slice(&count.to_le_bytes());
    block.extend(handles.iter().map(|_| FOPEN | FPIPE));
    for handle in handles {
        block.extend_from_slice(&handle.to_le_bytes()[..handle_bytes]);
    }
    Ok(block)
}

/// What `CreateProcessW` is refused with for a string holding NUL, as std refuses it.
fn nul_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "nul byte found in provided data",
    )
}

fn refuse_nul(text: &[u16]) -> io::Result<()> {
    if text.contains(&0) {
        Err(nul_error())
    } else {
        Ok(())
    }
}

const QUOTE: u16 = b'"' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const SPACE: u16 = b' ' as u16;
const TAB: u16 = b'\t' as u16;
const SLASH: u16 = b'/' as u16;
const COLON: u16 = b':' as u16;
const DOT: u16 = b'.' as u16;
const EQUALS: u16 = b'=' as u16;
const SEMICOLON: u16 = b';' as u16;
const APOSTROPHE: u16 = b'\'' as u16;

/// The command line `CreateProcessW` is given, NUL-terminated, as std's `make_command_line`
/// writes it for a program that is not a batch file: the program always in quotes, unescaped
/// (a path cannot hold a quote), then each argument after a space, quoted where it is empty or
/// holds a space or a tab, with every quote escaped and the backslashes before a quote (or
/// before the closing quote) doubled, so the child's `CommandLineToArgvW` (or the C runtime's
/// parser) recovers exactly `args`.
pub fn command_line(program: &[u16], args: &[Vec<u16>]) -> io::Result<Vec<u16>> {
    refuse_nul(program)?;
    let mut line = Vec::new();
    line.push(QUOTE);
    line.extend_from_slice(program);
    line.push(QUOTE);
    for arg in args {
        refuse_nul(arg)?;
        line.push(SPACE);
        let quote = arg.is_empty() || arg.iter().any(|&unit| unit == SPACE || unit == TAB);
        if quote {
            line.push(QUOTE);
        }
        let mut backslashes = 0_usize;
        for &unit in arg {
            if unit == BACKSLASH {
                backslashes += 1;
            } else {
                if unit == QUOTE {
                    // n backslashes before a quote become 2n + 1.
                    line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
                }
                backslashes = 0;
            }
            line.push(unit);
        }
        if quote {
            // n backslashes before the closing quote become 2n.
            line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
            line.push(QUOTE);
        }
    }
    line.push(0);
    Ok(line)
}

/// The variables libuv's `make_program_env` copies from the parent into a child's environment
/// when the environment it was given lacks them (`required_vars`, kept sorted there): Windows
/// programs misbehave without them, so Node's `env` never fully replaces the parent's on Windows.
pub const REQUIRED_VARIABLES: &[&str] = &[
    "HOMEDRIVE",
    "HOMEPATH",
    "LOGONSERVER",
    "PATH",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "USERDOMAIN",
    "USERNAME",
    "USERPROFILE",
    "WINDIR",
];

/// One unit upper-cased as `CompareStringOrdinal(…, bIgnoreCase = TRUE)` compares it: the simple
/// mapping of a character that stays one unit, anything else as it is.
fn upper(unit: u16) -> u16 {
    let Some(character) = char::from_u32(u32::from(unit)) else {
        return unit;
    };
    let mut mapped = character.to_uppercase();
    match (mapped.next(), mapped.next()) {
        (Some(single), None) => u16::try_from(u32::from(single)).unwrap_or(unit),
        _ => unit,
    }
}

/// libuv's `env_strncmp`: `name=value` compared, ignoring case, by what comes before its first
/// `=` (so `=C:=C:\x`, a drive's directory, sorts by an empty name, as there).
fn key(entry: &[u16]) -> impl Iterator<Item = u16> + '_ {
    entry
        .iter()
        .take_while(|&&unit| unit != EQUALS)
        .map(|&unit| upper(unit))
}

/// A child's environment as libuv's `make_program_env` composes it from Node's `env`: every
/// `name=value`, sorted by name ignoring case (as `CreateProcessW` requires of the block), with
/// each of [`REQUIRED_VARIABLES`] it lacks taken from the parent (`parent`, by that upper-case
/// name) where the parent has it. Entries come back as `name=value`, without a terminator.
pub fn program_environment(
    env: &[(Vec<u16>, Vec<u16>)],
    parent: impl Fn(&str) -> Option<Vec<u16>>,
) -> io::Result<Vec<Vec<u16>>> {
    let mut entries = Vec::with_capacity(env.len() + REQUIRED_VARIABLES.len());
    for (name, value) in env {
        refuse_nul(name)?;
        refuse_nul(value)?;
        let mut entry = name.clone();
        entry.push(EQUALS);
        entry.extend_from_slice(value);
        entries.push(entry);
    }
    for required in REQUIRED_VARIABLES {
        let name: Vec<u16> = required.encode_utf16().collect();
        let present = entries
            .iter()
            .any(|entry| key(entry).eq(name.iter().copied()));
        if present {
            continue;
        }
        if let Some(value) = parent(required) {
            refuse_nul(&value)?;
            let mut entry = name;
            entry.push(EQUALS);
            entry.extend_from_slice(&value);
            entries.push(entry);
        }
    }
    entries.sort_by(|a, b| key(a).cmp(key(b)));
    Ok(entries)
}

/// The block `CreateProcessW` takes with `CREATE_UNICODE_ENVIRONMENT`: each entry NUL-terminated,
/// then one more NUL (two where there are none, as std writes an empty one).
pub fn environment_block(entries: &[Vec<u16>]) -> Vec<u16> {
    let mut block = Vec::new();
    for entry in entries {
        block.extend_from_slice(entry);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// `PATH`'s value in a composed environment (libuv's `find_path`, which reads the block the child
/// is given, so a `PATH` copied from the parent counts).
pub fn find_path(entries: &[Vec<u16>]) -> Option<&[u16]> {
    let name: Vec<u16> = "PATH".encode_utf16().collect();
    entries.iter().find_map(|entry| {
        let split = entry.iter().position(|&unit| unit == EQUALS)?;
        let (held, value) = entry.split_at(split);
        (held.len() == name.len()
            && held
                .iter()
                .map(|&unit| upper(unit))
                .eq(name.iter().copied()))
        .then_some(&value[1..])
    })
}

fn is_separator(unit: u16) -> bool {
    unit == BACKSLASH || unit == SLASH
}

/// libuv's `search_path_join_test`: `dir` joined onto `cwd` the way cmd.exe would read it, then
/// `name`, then `.ext` where one is asked for; the candidate where `is_file` says it names a file.
fn join_test(
    dir: &[u16],
    name: &[u16],
    ext: &[u16],
    cwd: &[u16],
    is_file: &impl Fn(&[u16]) -> bool,
) -> Option<Vec<u16>> {
    let mut dir = dir;
    let mut cwd_len = cwd.len();
    if dir.len() > 2 && is_separator(dir[0]) && is_separator(dir[1]) {
        // A UNC path: no cwd.
        cwd_len = 0;
    } else if !dir.is_empty() && is_separator(dir[0]) {
        // A full path without a drive letter: only the cwd's drive.
        cwd_len = cwd_len.min(2);
    } else if dir.len() >= 2 && dir[1] == COLON && (dir.len() < 3 || !is_separator(dir[2])) {
        // A path relative to a drive (`D:..\x`): the cwd where it is on that drive.
        let same_drive = cwd.len() >= 2
            && cwd[..2]
                .iter()
                .map(|&unit| upper(unit))
                .eq(dir[..2].iter().map(|&unit| upper(unit)));
        if same_drive {
            dir = &dir[2..];
        } else {
            cwd_len = 0;
        }
    } else if dir.len() > 2 && dir[1] == COLON {
        // An absolute path with a drive letter.
        cwd_len = 0;
    }

    let mut candidate = Vec::with_capacity(cwd_len + dir.len() + name.len() + ext.len() + 4);
    candidate.extend_from_slice(&cwd[..cwd_len]);
    if cwd_len > 0
        && !candidate
            .last()
            .is_some_and(|&unit| is_separator(unit) || unit == COLON)
    {
        candidate.push(BACKSLASH);
    }
    candidate.extend_from_slice(dir);
    if !dir.is_empty()
        && !candidate
            .last()
            .is_some_and(|&unit| is_separator(unit) || unit == COLON)
    {
        candidate.push(BACKSLASH);
    }
    candidate.extend_from_slice(name);
    if !ext.is_empty() {
        if !name.is_empty() && candidate.last() != Some(&DOT) {
            candidate.push(DOT);
        }
        candidate.extend_from_slice(ext);
    }
    is_file(&candidate).then_some(candidate)
}

/// libuv's `path_search_walk_ext`: the name as given where it has an extension, then with `.com`
/// appended, then with `.exe`.
fn walk_ext(
    dir: &[u16],
    name: &[u16],
    cwd: &[u16],
    has_ext: bool,
    is_file: &impl Fn(&[u16]) -> bool,
) -> Option<Vec<u16>> {
    if has_ext && let Some(found) = join_test(dir, name, &[], cwd, is_file) {
        return Some(found);
    }
    let com: Vec<u16> = "com".encode_utf16().collect();
    let exe: Vec<u16> = "exe".encode_utf16().collect();
    join_test(dir, name, &com, cwd, is_file).or_else(|| join_test(dir, name, &exe, cwd, is_file))
}

/// The program `CreateProcessW` is given as `lpApplicationName`, found as libuv's `search_path`
/// finds it (what makes Node's `spawn("node")` work): a name with a directory in it is looked
/// for there only, relative to `cwd`; a bare name in `cwd` first (unless
/// `NoDefaultCurrentDirectoryInExePath` is set: `search_cwd`), then in each of `path`'s
/// directories, which may be quoted. In each place the name as given is tried where it has an
/// extension, then `.com` and `.exe` appended. `None` where nothing is found, which the caller
/// answers as libuv does, `ERROR_FILE_NOT_FOUND` (Node's `ENOENT`). Returned without a terminator.
pub fn resolve_program(
    file: &[u16],
    cwd: &[u16],
    path: Option<&[u16]>,
    search_cwd: bool,
    is_file: impl Fn(&[u16]) -> bool,
) -> Option<Vec<u16>> {
    if file.is_empty() || file == [DOT] {
        return None;
    }
    let name_start = file
        .iter()
        .rposition(|&unit| is_separator(unit) || unit == COLON)
        .map_or(0, |at| at + 1);
    let (dir, name) = file.split_at(name_start);
    let has_ext = name
        .iter()
        .position(|&unit| unit == DOT)
        .is_some_and(|dot| dot + 1 < name.len());

    if !dir.is_empty() {
        return walk_ext(dir, name, cwd, has_ext, &is_file);
    }
    if search_cwd && let Some(found) = walk_ext(&[], file, cwd, has_ext, &is_file) {
        return Some(found);
    }
    let path = path?;
    let mut rest = path;
    loop {
        // One slice of `path`: to the next `;`, or, where it starts with a quote, past the
        // matching quote first.
        let starts_quoted = rest
            .first()
            .is_some_and(|&unit| unit == QUOTE || unit == APOSTROPHE);
        let search_from = if starts_quoted {
            rest[1..]
                .iter()
                .position(|&unit| unit == rest[0])
                .map_or(rest.len(), |at| at + 1)
        } else {
            0
        };
        let end = rest[search_from..]
            .iter()
            .position(|&unit| unit == SEMICOLON)
            .map_or(rest.len(), |at| search_from + at);
        let mut dir = &rest[..end];
        if dir
            .first()
            .is_some_and(|&unit| unit == QUOTE || unit == APOSTROPHE)
        {
            dir = &dir[1..];
        }
        if dir
            .last()
            .is_some_and(|&unit| unit == QUOTE || unit == APOSTROPHE)
        {
            dir = &dir[..dir.len() - 1];
        }
        // An empty slice is skipped; one that is only quotes is searched as the cwd, as there.
        if end > 0
            && let Some(found) = walk_ext(dir, file, cwd, has_ext, &is_file)
        {
            return Some(found);
        }
        if end >= rest.len() {
            return None;
        }
        rest = &rest[end + 1..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn narrow(units: &[u16]) -> String {
        String::from_utf16_lossy(units)
    }

    #[test]
    fn the_inheritance_block_is_libuvs_byte_for_byte() {
        // Seven pipes, as the module host is started (stdin, stdout, stderr and fds 3 to 6), on
        // 64-bit Windows: a 32-bit count, seven FOPEN | FPIPE bytes, seven unaligned handles.
        let handles = [
            0x1a4,
            0x1a8,
            0x1ac,
            0x1b0,
            0x1b4,
            0x1b8,
            0x0123_4567_89ab_cdef,
        ];
        let block = crt_inheritance_block(&handles, 8);
        let mut expected = vec![7, 0, 0, 0];
        expected.extend([0x09; 7]);
        expected.extend([0xa4, 0x01, 0, 0, 0, 0, 0, 0]);
        expected.extend([0xa8, 0x01, 0, 0, 0, 0, 0, 0]);
        expected.extend([0xac, 0x01, 0, 0, 0, 0, 0, 0]);
        expected.extend([0xb0, 0x01, 0, 0, 0, 0, 0, 0]);
        expected.extend([0xb4, 0x01, 0, 0, 0, 0, 0, 0]);
        expected.extend([0xb8, 0x01, 0, 0, 0, 0, 0, 0]);
        expected.extend([0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]);
        assert_eq!(block.ok(), Some(expected));
        // CHILD_STDIO_SIZE(7) on 64-bit: 4 + 7 + 8 * 7.
        assert_eq!(
            crt_inheritance_block(&handles, 8).map(|b| b.len()).ok(),
            Some(67)
        );
    }

    #[test]
    fn the_inheritance_block_on_32_bit_windows_has_four_byte_handles() {
        let block = crt_inheritance_block(&[4, 8, 0xffff_ffff], 4);
        let mut expected = vec![3, 0, 0, 0, 0x09, 0x09, 0x09];
        expected.extend([4, 0, 0, 0, 8, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(block.ok(), Some(expected));
    }

    #[test]
    fn the_inheritance_block_holds_between_three_and_255_descriptors() {
        assert!(crt_inheritance_block(&[1, 2], 8).is_err());
        assert!(crt_inheritance_block(&[1; 256], 8).is_err());
        assert!(crt_inheritance_block(&[1, 2, 3], 2).is_err());
        let block = crt_inheritance_block(&[1; 255], 8).unwrap_or_default();
        assert_eq!(&block[..5], &[255, 0, 0, 0, 0x09]);
        // Still under `cbReserved2`'s 65535.
        assert_eq!(block.len(), 4 + 255 * 9);
    }

    fn line(program: &str, args: &[&str]) -> String {
        let args: Vec<Vec<u16>> = args.iter().map(|arg| wide(arg)).collect();
        let mut written = command_line(&wide(program), &args).unwrap_or_default();
        assert_eq!(written.pop(), Some(0), "NUL-terminated");
        narrow(&written)
    }

    #[test]
    fn the_command_line_is_quoted_as_std_quotes_it() {
        assert_eq!(
            line(
                r"C:\Program Files\nodejs\node.exe",
                &[r"C:\eo\moduleHost.mjs"]
            ),
            r#""C:\Program Files\nodejs\node.exe" C:\eo\moduleHost.mjs"#
        );
        assert_eq!(line("node", &[""]), r#""node" """#);
        assert_eq!(
            line("node", &["a b", "tab\there"]),
            "\"node\" \"a b\" \"tab\there\""
        );
        // A quote is escaped; the backslashes before it double, plus one.
        assert_eq!(line("node", &[r#"say "hi""#]), r#""node" "say \"hi\"""#);
        assert_eq!(line("node", &[r#"a\"b"#]), r#""node" a\\\"b"#);
        // Backslashes elsewhere stay as they are; before a closing quote they double.
        assert_eq!(line("node", &[r"C:\a b\"]), r#""node" "C:\a b\\""#);
        assert_eq!(line("node", &[r"C:\ab\"]), r#""node" C:\ab\"#);
        assert_eq!(line("node", &[]), r#""node""#);
    }

    #[test]
    fn nul_anywhere_is_refused_as_std_refuses_it() {
        let refused = command_line(&wide("node"), &[vec![b'a' as u16, 0]]);
        assert_eq!(
            refused.map_err(|error| error.kind()),
            Err(io::ErrorKind::InvalidInput)
        );
        assert!(command_line(&[b'n' as u16, 0], &[]).is_err());
        assert!(program_environment(&[(wide("A"), vec![0])], |_| None).is_err());
    }

    #[test]
    fn the_environment_is_sorted_ignoring_case_with_the_required_ones_filled_in() {
        let env = [
            (wide("zeta"), wide("1")),
            (wide("Path"), wide(r"C:\bin")),
            (wide("alpha"), wide("2")),
            (wide("SystemRoot"), wide(r"C:\Windows")),
        ];
        let parent = |name: &str| match name {
            "PATH" => Some(wide(r"C:\parent")),
            "SYSTEMROOT" => Some(wide(r"D:\other")),
            "TEMP" => Some(wide(r"C:\Temp")),
            "WINDIR" => Some(wide(r"C:\Windows")),
            _ => None,
        };
        let entries = program_environment(&env, parent).unwrap_or_default();
        let entries: Vec<String> = entries.iter().map(|entry| narrow(entry)).collect();
        // What it was given wins over the parent's, and keeps its own spelling; what it lacked
        // and the parent has is added, upper-case, in its place in the order.
        assert_eq!(
            entries,
            [
                "alpha=2",
                r"Path=C:\bin",
                r"SystemRoot=C:\Windows",
                r"TEMP=C:\Temp",
                r"WINDIR=C:\Windows",
                "zeta=1",
            ]
        );
        let entries = program_environment(&env, parent).unwrap_or_default();
        assert_eq!(find_path(&entries).map(narrow).as_deref(), Some(r"C:\bin"));
        let block = environment_block(&entries);
        assert_eq!(
            narrow(&block),
            "alpha=2\0Path=C:\\bin\0SystemRoot=C:\\Windows\0TEMP=C:\\Temp\0WINDIR=C:\\Windows\0zeta=1\0\0"
        );
    }

    #[test]
    fn a_path_copied_from_the_parent_is_the_one_searched() {
        let entries = program_environment(&[(wide("ONLY"), wide("this"))], |name| {
            (name == "PATH").then(|| wide(r"C:\parent"))
        })
        .unwrap_or_default();
        assert_eq!(
            find_path(&entries).map(narrow).as_deref(),
            Some(r"C:\parent")
        );
    }

    #[test]
    fn an_empty_environment_block_is_two_nuls() {
        assert_eq!(environment_block(&[]), vec![0, 0]);
        let none = program_environment(&[], |_| None).unwrap_or_default();
        assert!(none.is_empty());
    }

    fn found(
        file: &str,
        cwd: &str,
        path: Option<&str>,
        search_cwd: bool,
        files: &[&str],
    ) -> Option<String> {
        let files: Vec<Vec<u16>> = files.iter().map(|file| wide(file)).collect();
        let path = path.map(wide);
        resolve_program(
            &wide(file),
            &wide(cwd),
            path.as_deref(),
            search_cwd,
            |candidate| files.iter().any(|file| file == candidate),
        )
        .map(|found| narrow(&found))
    }

    #[test]
    fn a_program_with_a_directory_is_looked_for_there_only() {
        let node = r"C:\Program Files\nodejs\node.exe";
        assert_eq!(
            found(node, r"C:\work", None, true, &[node]).as_deref(),
            Some(node)
        );
        // `.exe` appended where the name has no extension.
        assert_eq!(
            found(
                r"C:\Program Files\nodejs\node",
                r"C:\work",
                None,
                true,
                &[node]
            )
            .as_deref(),
            Some(node)
        );
        // Relative to the cwd; and not on PATH, even where it is there.
        assert_eq!(
            found(
                r"bin\node",
                r"C:\work",
                Some(r"C:\bin"),
                true,
                &[r"C:\work\bin\node.exe"]
            )
            .as_deref(),
            Some(r"C:\work\bin\node.exe")
        );
        assert_eq!(
            found(
                r"bin\node",
                r"C:\work",
                Some(r"C:\"),
                true,
                &[r"C:\bin\node.exe"]
            ),
            None
        );
        // Rooted without a drive: the cwd's drive.
        assert_eq!(
            found(
                r"\tools\node.exe",
                r"D:\work",
                None,
                true,
                &[r"D:\tools\node.exe"]
            )
            .as_deref(),
            Some(r"D:\tools\node.exe")
        );
        // A UNC path as it is.
        assert_eq!(
            found(
                r"\\host\share\node.exe",
                r"C:\work",
                None,
                true,
                &[r"\\host\share\node.exe"]
            )
            .as_deref(),
            Some(r"\\host\share\node.exe")
        );
        // Relative to a drive: the cwd where it is on that drive.
        assert_eq!(
            found(
                r"c:tools\node.exe",
                r"C:\work",
                None,
                true,
                &[r"C:\work\tools\node.exe"]
            )
            .as_deref(),
            Some(r"C:\work\tools\node.exe")
        );
    }

    #[test]
    fn a_bare_name_is_looked_for_in_the_cwd_then_on_path_com_before_exe() {
        let path = r#"C:\one;;"C:\two;quoted";C:\three\"#;
        assert_eq!(
            found(
                "node",
                r"C:\work",
                Some(path),
                true,
                &[r"C:\work\node.exe", r"C:\three\node.exe"]
            )
            .as_deref(),
            Some(r"C:\work\node.exe")
        );
        // Not in the cwd where NoDefaultCurrentDirectoryInExePath is set.
        assert_eq!(
            found(
                "node",
                r"C:\work",
                Some(path),
                false,
                &[r"C:\work\node.exe", r"C:\three\node.exe"]
            )
            .as_deref(),
            Some(r"C:\three\node.exe")
        );
        // A quoted directory may hold `;`.
        assert_eq!(
            found(
                "node",
                r"C:\work",
                Some(path),
                true,
                &[r"C:\two;quoted\node.exe"]
            )
            .as_deref(),
            Some(r"C:\two;quoted\node.exe")
        );
        assert_eq!(
            found(
                "node",
                r"C:\work",
                Some(path),
                true,
                &[r"C:\one\node.com", r"C:\one\node.exe"]
            )
            .as_deref(),
            Some(r"C:\one\node.com")
        );
        // An extension is tried as given first, then appended to (not replaced).
        assert_eq!(
            found(
                "node.cmd",
                r"C:\w",
                Some(r"C:\one"),
                true,
                &[r"C:\one\node.cmd.exe"]
            )
            .as_deref(),
            Some(r"C:\one\node.cmd.exe")
        );
        assert_eq!(found("node", r"C:\work", None, true, &[]), None);
        assert_eq!(
            found("", r"C:\work", Some(r"C:\one"), true, &[r"C:\one\.exe"]),
            None
        );
        assert_eq!(
            found(".", r"C:\work", Some(r"C:\one"), true, &[r"C:\one\..exe"]),
            None
        );
    }
}
