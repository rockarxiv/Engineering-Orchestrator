//! The process table, and who carries a tree's mark: `readProcessTable`, `readProcessTableSync`
//! and the three readers beneath them in `processTree.ts`.
//!
//! - **Linux** reads `/proc`: `/proc/<pid>/stat` for the parent, the state and the start time
//!   (field 22, in clock ticks since boot), and `/proc/<pid>/environ` for the mark. Another
//!   user's environment is not readable, and not ours to end.
//! - **macOS** runs `/bin/ps` by its path, never looked up on PATH (EO-640): once for
//!   `pid ppid stat lstart`, and once more, with `-wwE`, for every environment, only when a mark
//!   is asked for.
//! - **Windows** runs Windows' own PowerShell by its System32 path, with module autoloading off
//!   and `Get-CimInstance`'s module imported by its path (EO-645), for every process's pid,
//!   parent and creation time as a FILETIME. Windows' environment is not read: a tree there is
//!   found by parentage alone.
//!
//! Windows' table is the same CIM query the TypeScript runs, not the Win32 snapshot API
//! (`CreateToolhelp32Snapshot`). The snapshot has a parent pid but no creation time; a creation
//! time has to be asked of each process with `OpenProcess` and `GetProcessTimes`, which a
//! process that is not an administrator is refused for some processes — another user's, an
//! elevated one, a protected one — that CIM lists with their creation dates. The two would not
//! yield the same set, and a row without a creation time cannot be told apart from a stranger
//! who inherited its pid (`windows_members` in `tree.rs`), so the snapshot is not used.

use crate::platform::Platform;
use crate::system_exe::windows_system_executable;
use crate::warn::warn;
use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::time::Duration;

/// A pid read from a field that is not a number: `Number()` gave NaN, which no pid equals.
pub const NOT_A_PID: i64 = i64::MIN;

/// One process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessRow {
    pub pid: i64,
    pub ppid: i64,
    /// When the process started, as the platform says it — what tells a reused pid apart.
    pub start: String,
    pub zombie: bool,
}

/// pid → row, iterated in the order the rows were read, as a JavaScript `Map` is; and the pids
/// whose environment carries the mark asked for.
#[derive(Clone, Debug, Default)]
pub struct ProcessTable {
    order: Vec<i64>,
    rows: HashMap<i64, ProcessRow>,
    marked_order: Vec<i64>,
    marked: HashSet<i64>,
}

impl ProcessTable {
    /// `rows.set(pid, row)`: a pid read twice keeps its first place and its last row.
    pub fn insert(&mut self, row: ProcessRow) {
        let pid = row.pid;
        if self.rows.insert(pid, row).is_none() {
            self.order.push(pid);
        }
    }

    /// `marked.add(pid)`.
    pub fn mark(&mut self, pid: i64) {
        if self.marked.insert(pid) {
            self.marked_order.push(pid);
        }
    }

    pub fn get(&self, pid: i64) -> Option<&ProcessRow> {
        self.rows.get(&pid)
    }

    pub fn contains(&self, pid: i64) -> bool {
        self.rows.contains_key(&pid)
    }

    pub fn is_marked(&self, pid: i64) -> bool {
        self.marked.contains(&pid)
    }

    /// Every row, in the order read.
    pub fn rows(&self) -> impl Iterator<Item = &ProcessRow> {
        self.order.iter().filter_map(|pid| self.rows.get(pid))
    }

    /// Every marked pid, in the order found.
    pub fn marked(&self) -> impl Iterator<Item = i64> + '_ {
        self.marked_order.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

/// The environment variable a tree's processes carry.
pub const TREE_MARKER_VARIABLE: &str = "EO_PROCESS_TREE";

/// macOS's `ps`, by its path (EO-640).
const DARWIN_PS: &str = "/bin/ps";

/// How long one look at Windows' table, or one taskkill, is given before it is given up on
/// (EO-502).
pub const WINDOWS_LOOK_TIMEOUT_MS: u64 = 10_000;

/// Windows' own PowerShell, below System32.
pub const WINDOWS_POWERSHELL: &str = "WindowsPowerShell\\v1.0\\powershell.exe";

/// Every process with its parent and creation time, as `pid ppid FILETIME` lines (EO-645).
pub const WINDOWS_TABLE_ARGS: [&str; 4] = [
    "-NoProfile",
    "-NonInteractive",
    "-Command",
    "$PSModuleAutoLoadingPreference = 'None'; Import-Module -Name ($PSHOME + '\\Modules\\CimCmdlets'); Get-CimInstance -Query 'SELECT ProcessId, ParentProcessId, CreationDate FROM Win32_Process' | ForEach-Object { '{0} {1} {2}' -f $_.ProcessId, $_.ParentProcessId, $(if ($_.CreationDate) { $_.CreationDate.ToFileTimeUtc() } else { 0 }) }",
];

const DARWIN_ROWS: [&str; 3] = ["-A", "-o", "pid=,ppid=,stat=,lstart="];
const DARWIN_ENVIRONMENTS: [&str; 4] = ["-A", "-wwE", "-o", "pid=,command="];

/// The process table, and who carries `marker`; `None` where it cannot be read, said once to
/// the log for each look that failed.
pub async fn read_process_table(marker: Option<&str>) -> Option<ProcessTable> {
    match read(Platform::current(), marker).await {
        Ok(table) => table,
        Err(error) => {
            warn(&format!("[eo] could not read the process table: {error}"));
            None
        }
    }
}

async fn read(platform: Platform, marker: Option<&str>) -> Result<Option<ProcessTable>, String> {
    match platform {
        Platform::Linux => {
            let marker = marker.map(str::to_string);
            let table = tokio::task::spawn_blocking(move || linux_table(marker.as_deref()))
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?;
            Ok(Some(table))
        }
        Platform::Darwin => {
            let listing = run(DARWIN_PS, &DARWIN_ROWS, None).await?;
            let environments = match marker {
                Some(_) => Some(run(DARWIN_PS, &DARWIN_ENVIRONMENTS, None).await?),
                None => None,
            };
            Ok(Some(darwin_table(
                &listing,
                environments.as_deref(),
                marker,
            )))
        }
        Platform::Win32 => {
            let powershell = windows_system_executable(WINDOWS_POWERSHELL, None);
            let listing = run(
                &powershell,
                &WINDOWS_TABLE_ARGS,
                Some(Duration::from_millis(WINDOWS_LOOK_TIMEOUT_MS)),
            )
            .await?;
            Ok(Some(windows_table(&listing)))
        }
        Platform::Other(_) => Ok(None),
    }
}

/// The same, synchronously, for the one place that cannot wait: a process on its way out.
/// Nothing is said of a failure this late.
pub fn read_process_table_sync(marker: Option<&str>) -> Option<ProcessTable> {
    match Platform::current() {
        Platform::Linux => linux_table(marker).ok(),
        Platform::Darwin => {
            let listing = run_sync(DARWIN_PS, &DARWIN_ROWS, None)?;
            let environments = match marker {
                Some(_) => Some(run_sync(DARWIN_PS, &DARWIN_ENVIRONMENTS, None)?),
                None => None,
            };
            Some(darwin_table(&listing, environments.as_deref(), marker))
        }
        Platform::Win32 => {
            let powershell = windows_system_executable(WINDOWS_POWERSHELL, None);
            let listing = run_sync(
                &powershell,
                &WINDOWS_TABLE_ARGS,
                Some(Duration::from_millis(WINDOWS_LOOK_TIMEOUT_MS)),
            )?;
            Some(windows_table(&listing))
        }
        Platform::Other(_) => None,
    }
}

/// `/proc`, every numeric entry.
fn linux_table(marker: Option<&str>) -> std::io::Result<ProcessTable> {
    let mut table = ProcessTable::default();
    let needle = marker.map(|marker| format!("{TREE_MARKER_VARIABLE}={marker}"));
    for entry in std::fs::read_dir("/proc")? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let directory = entry.path();
        // Gone between the listing and the read.
        let Ok(stat) = std::fs::read(directory.join("stat")) else {
            continue;
        };
        let pid = name.parse().unwrap_or(NOT_A_PID);
        table.insert(linux_row(pid, &stat));
        if let Some(needle) = &needle
            && std::fs::read(directory.join("environ"))
                .is_ok_and(|environ| environ_holds(&environ, needle.as_bytes()))
        {
            table.mark(pid);
        }
    }
    Ok(table)
}

/// `/proc/<pid>/stat` — `pid (comm) state ppid …`, where comm may hold spaces and parentheses
/// of its own: the fields are counted from the last `)`.
pub fn linux_row(pid: i64, stat: &[u8]) -> ProcessRow {
    let fields = linux_fields(stat);
    let state = fields.first().map(String::as_str).unwrap_or_default();
    ProcessRow {
        pid,
        ppid: fields.get(1).map_or(NOT_A_PID, |field| js_pid(field)),
        // starttime is field 22 of the line, the 20th after comm.
        start: fields.get(19).cloned().unwrap_or_default(),
        zombie: state == "Z" || state == "X",
    }
}

fn linux_fields(stat: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(stat);
    let from = text.rfind(')').map_or(1, |index| index + 2);
    text.get(from..)
        .unwrap_or_default()
        .split(' ')
        .map(str::to_string)
        .collect()
}

/// The start time `/proc/<pid>/stat` gives now, or `None` where the process has gone.
pub fn linux_start(pid: i64) -> Option<String> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    Some(linux_fields(&stat).get(19).cloned().unwrap_or_default())
}

/// Whether `environ` holds exactly `needle` as one of its variables:
/// `` `\0${environ}\0`.includes(`\0${needle}\0`) ``.
pub fn environ_holds(environ: &[u8], needle: &[u8]) -> bool {
    let mut haystack = Vec::with_capacity(environ.len() + 2);
    haystack.push(0);
    haystack.extend_from_slice(environ);
    haystack.push(0);
    let mut wanted = Vec::with_capacity(needle.len() + 2);
    wanted.push(0);
    wanted.extend_from_slice(needle);
    wanted.push(0);
    haystack
        .windows(wanted.len())
        .any(|window| window == wanted.as_slice())
}

/// `Number(text)` for a field that is a pid: whitespace trimmed, empty as 0, anything that is not
/// a whole number as NaN (`NOT_A_PID`).
fn js_pid(text: &str) -> i64 {
    let text = js_trim(text);
    if text.is_empty() {
        return 0;
    }
    text.parse().unwrap_or(NOT_A_PID)
}

/// `String.prototype.trim`: JavaScript's whitespace and line terminators, not Rust's.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// `\s` in a JavaScript regular expression, and what `trim` takes away.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// Leading whitespace, then a run of ASCII digits: the digits and what follows them.
fn leading_digits(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start_matches(is_js_space);
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    (end > 0).then(|| text.split_at(end))
}

/// One line of `ps -A -o pid=,ppid=,stat=,lstart=`, as `^\s*(\d+)\s+(\d+)\s+(\S+)\s+(.+?)\s*$`
/// matches it.
pub fn darwin_row(line: &str) -> Option<ProcessRow> {
    let (pid, rest) = leading_digits(line)?;
    if !rest.starts_with(is_js_space) {
        return None;
    }
    let (ppid, rest) = leading_digits(rest)?;
    if !rest.starts_with(is_js_space) {
        return None;
    }
    let rest = rest.trim_start_matches(is_js_space);
    let stat_end = rest.find(is_js_space)?;
    let (stat, rest) = rest.split_at(stat_end);
    let start = rest.trim_matches(is_js_space);
    if stat.is_empty() || start.is_empty() || start.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some(ProcessRow {
        pid: js_pid(pid),
        ppid: js_pid(ppid),
        start: start.to_string(),
        zombie: stat.starts_with('Z'),
    })
}

/// macOS's two listings, read.
pub fn darwin_table(
    listing: &str,
    environments: Option<&str>,
    marker: Option<&str>,
) -> ProcessTable {
    let mut table = ProcessTable::default();
    for line in listing.split('\n') {
        if let Some(row) = darwin_row(line) {
            table.insert(row);
        }
    }
    if let (Some(environments), Some(marker)) = (environments, marker) {
        let needle = format!(" {TREE_MARKER_VARIABLE}={marker} ");
        for line in environments.split('\n') {
            // The environment follows the command, space-separated; the mark is a whole word
            // of it.
            let Some((pid, rest)) = leading_digits(line) else {
                continue;
            };
            if rest.starts_with(is_js_space) && format!(" {line} ").contains(&needle) {
                table.mark(js_pid(pid));
            }
        }
    }
    table
}

/// Windows' listing, read: `^\s*(\d+)\s+(\d+)\s+(\d+)\s*$` on every line.
pub fn windows_table(listing: &str) -> ProcessTable {
    let mut table = ProcessTable::default();
    for line in listing.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let words: Vec<&str> = line.split(is_js_space).filter(|w| !w.is_empty()).collect();
        if words.len() != 3
            || !words
                .iter()
                .all(|word| word.bytes().all(|byte| byte.is_ascii_digit()))
        {
            continue;
        }
        table.insert(ProcessRow {
            pid: js_pid(words[0]),
            ppid: js_pid(words[1]),
            start: words[2].to_string(),
            zombie: false,
        });
    }
    table
}

/// `execFile(command, args)`: its stdout, or what Node's error would say first.
async fn run(command: &str, args: &[&str], timeout: Option<Duration>) -> Result<String, String> {
    let mut process = tokio::process::Command::new(command);
    process
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::sys::hide_window(&mut process);
    let output = process.output();
    let output = match timeout {
        Some(limit) => match tokio::time::timeout(limit, output).await {
            Ok(output) => output,
            Err(_) => return Err(format!("Command failed: {}", command_line(command, args))),
        },
        None => output.await,
    };
    let output = output.map_err(|error| spawn_error(command, &error))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Command failed: {}\n{stderr}",
            command_line(command, args)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `execFileSync(command, args)`: its stdout, or `None`.
fn run_sync(command: &str, args: &[&str], timeout: Option<Duration>) -> Option<String> {
    let mut process = std::process::Command::new(command);
    process
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::sys::hide_window_std(&mut process);
    let output = crate::run_command::output_within(process, timeout).ok()??;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn command_line(command: &str, args: &[&str]) -> String {
    std::iter::once(command)
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `spawn <command> <CODE>`, as Node's spawn error reads.
fn spawn_error(command: &str, error: &std::io::Error) -> String {
    format!("spawn {command} {}", crate::sys::error_code(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_stat_line_whose_comm_holds_parentheses_and_spaces() {
        let stat = b"4242 (a (b) c) S 17 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10 0 0\n";
        let row = linux_row(4242, stat);
        assert_eq!(row.ppid, 17);
        assert_eq!(row.start, "987654");
        assert!(!row.zombie);
        assert!(linux_row(1, b"1 (x) Z 0").zombie);
        assert!(linux_row(1, b"1 (x) X 0").zombie);
        assert_eq!(linux_row(1, b"1 (x) S").ppid, NOT_A_PID);
        assert_eq!(linux_row(1, b"1 (x) S").start, "");
    }

    #[test]
    fn finds_the_mark_only_whole() {
        let environ = b"A=1\0EO_PROCESS_TREE=abc\0B=2";
        assert!(environ_holds(environ, b"EO_PROCESS_TREE=abc"));
        assert!(!environ_holds(environ, b"EO_PROCESS_TREE=ab"));
        assert!(!environ_holds(
            b"XEO_PROCESS_TREE=abc",
            b"EO_PROCESS_TREE=abc"
        ));
    }

    #[test]
    fn reads_ps_as_the_typescript_matches_it() {
        let table = darwin_table(
            "  501   1 Ss   Mon Jan  1 10:00:00 2026  \n  7   501 Z+ Tue\nx 1 S y\n1 2 S\n",
            Some(
                " 501 node EO_PROCESS_TREE=m A=1\n 7 sh EO_PROCESS_TREE=mm\n 9 sh EO_PROCESS_TREE=m",
            ),
            Some("m"),
        );
        let row = table.get(501).cloned();
        assert_eq!(
            row,
            Some(ProcessRow {
                pid: 501,
                ppid: 1,
                start: "Mon Jan  1 10:00:00 2026".to_string(),
                zombie: false
            })
        );
        assert!(table.get(7).is_some_and(|row| row.zombie));
        assert_eq!(table.len(), 2);
        assert_eq!(table.marked().collect::<Vec<_>>(), vec![501, 9]);
    }

    #[test]
    fn reads_windows_lines_and_nothing_else() {
        let table = windows_table(
            "10 2 133000000000000000\r\n 11 10 133000000000100000 \r\nnot a row\r\n12 11\r\n13 1 2 3\r\n",
        );
        assert_eq!(table.len(), 2);
        assert_eq!(
            table.get(11).map(|row| row.start.as_str()),
            Some("133000000000100000")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_this_process_and_its_mark_from_proc() {
        let table = linux_table(None).ok();
        let own = i64::from(std::process::id());
        assert!(table.is_some_and(|table| table.contains(own)));
    }
}
