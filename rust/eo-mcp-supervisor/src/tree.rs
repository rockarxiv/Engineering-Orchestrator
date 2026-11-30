//! The process table on Linux and macOS, and the walk over it that says what the server's tree
//! is (EO-494): `processTable` and `descendants` in `superviseStdioServer.mjs`, as pure
//! functions of what was read, so they can be held to the file's own reading of a line.

// Compiled on Windows only for its tests, where the POSIX walk has no caller.
#![cfg_attr(not(unix), allow(dead_code))]

use std::collections::{HashMap, HashSet};

/// `{ ppid, start, zombie, marked }`: one process. `start` is what tells a reused pid apart from
/// the process once seen under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub ppid: i64,
    pub start: String,
    pub zombie: bool,
    pub marked: bool,
}

/// A pid that could not be read as one: `Number()` gave NaN, which no pid ever equals.
pub const NOT_A_PID: i64 = i64::MIN;

/// pid → row, iterated in the order the rows were read, as a JavaScript `Map` is.
#[derive(Debug, Default)]
pub struct Table {
    order: Vec<i64>,
    rows: HashMap<i64, Row>,
}

impl Table {
    /// `table.set(pid, row)`: a pid read twice keeps its first place and its last row.
    pub fn insert(&mut self, pid: i64, row: Row) {
        if self.rows.insert(pid, row).is_none() {
            self.order.push(pid);
        }
    }

    pub fn get(&self, pid: i64) -> Option<&Row> {
        self.rows.get(&pid)
    }

    pub fn get_mut(&mut self, pid: i64) -> Option<&mut Row> {
        self.rows.get_mut(&pid)
    }

    fn iter(&self) -> impl Iterator<Item = (i64, &Row)> {
        self.order
            .iter()
            .filter_map(|pid| self.rows.get(pid).map(|row| (*pid, row)))
    }
}

/// Every descendant of the server seen so far, pid → start, in the order first seen.
#[derive(Debug, Default)]
pub struct Known {
    order: Vec<i64>,
    starts: HashMap<i64, String>,
}

impl Known {
    fn set(&mut self, pid: i64, start: String) {
        if self.starts.insert(pid, start).is_none() {
            self.order.push(pid);
        }
    }

    fn iter(&self) -> impl Iterator<Item = (i64, &String)> {
        self.order
            .iter()
            .filter_map(|pid| self.starts.get(pid).map(|start| (*pid, start)))
    }
}

/// A set that answers in the order things were added, as a JavaScript `Set` does.
#[derive(Debug, Default)]
struct Ordered {
    order: Vec<i64>,
    seen: HashSet<i64>,
}

impl Ordered {
    fn add(&mut self, pid: i64) {
        if self.seen.insert(pid) {
            self.order.push(pid);
        }
    }
}

/// `Number(text)` for a field that is a pid, NaN as `NOT_A_PID`.
fn pid_number(text: &str) -> i64 {
    let value = crate::js::number(text);
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15 {
        // In range and whole, so the cast is exact.
        value as i64
    } else {
        NOT_A_PID
    }
}

/// `/proc/<pid>/stat` — `pid (comm) state ppid …`, where comm may hold spaces and parentheses —
/// as the file reads it: everything after the last `)`, split on single spaces.
pub fn linux_row(stat: &[u8], marked: bool) -> Row {
    let from = stat
        .iter()
        .rposition(|byte| *byte == b')')
        .map_or(1, |index| index + 2);
    let rest = String::from_utf8_lossy(stat.get(from..).unwrap_or_default()).into_owned();
    let fields: Vec<&str> = rest.split(' ').collect();
    let state = fields.first().copied().unwrap_or_default();
    Row {
        ppid: fields.get(1).map_or(NOT_A_PID, |field| pid_number(field)),
        start: fields.get(19).copied().unwrap_or_default().to_string(),
        zombie: state == "Z" || state == "X",
        marked,
    }
}

/// Whether `environ` — a process's `/proc/<pid>/environ` — holds exactly `needle` as one of its
/// variables.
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

/// Leading whitespace, then a run of ASCII digits: the digits and what follows them.
fn leading_digits(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    (end > 0).then(|| text.split_at(end))
}

/// One line of `ps -A -o pid=,ppid=,stat=,lstart=`, matched as the file matches it:
/// `^\s*(\d+)\s+(\d+)\s+(\S+)\s+(.+?)\s*$`.
pub fn darwin_row(line: &str) -> Option<(i64, Row)> {
    let (pid, rest) = leading_digits(line)?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let (ppid, rest) = leading_digits(rest)?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    let stat_end = rest.find(char::is_whitespace)?;
    let (stat, rest) = rest.split_at(stat_end);
    let start = rest.trim();
    if stat.is_empty() || start.is_empty() || start.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some((
        pid_number(pid),
        Row {
            ppid: pid_number(ppid),
            start: start.to_string(),
            zombie: stat.starts_with('Z'),
            marked: false,
        },
    ))
}

/// The pid that begins a line of `ps -A -wwE -o pid=,command=`: `^\s*(\d+)\s`.
pub fn darwin_pid(line: &str) -> Option<i64> {
    let (pid, rest) = leading_digits(line)?;
    rest.starts_with(char::is_whitespace)
        .then(|| pid_number(pid))
}

/// Whether a line of `ps -wwE` carries `needle` as a word of its own.
pub fn darwin_line_holds(line: &str, needle: &str) -> bool {
    format!(" {line} ").contains(&format!(" {needle} "))
}

/// `descendants`: the server's tree now, the server itself left out — what is in its cgroup
/// (`contained`); the server's descendants while it is still this process's child
/// (`child_running`); those of every remembered descendant that is still the same process; and
/// every process carrying the mark. Never this process. Remembers what it finds in `known`.
pub fn descendants(
    table: Option<&Table>,
    contained: &[i64],
    child: i64,
    child_running: bool,
    own: i64,
    known: &mut Known,
) -> Vec<i64> {
    let mut found = Ordered::default();
    for &pid in contained {
        if pid != child && pid != own {
            found.add(pid);
        }
    }
    let Some(table) = table else {
        return found.order;
    };
    let mut seeds = Vec::new();
    if child_running {
        seeds.push(child);
    }
    for (pid, start) in known.iter() {
        if table.get(pid).is_some_and(|row| row.start == *start) {
            seeds.push(pid);
        }
    }
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    for (pid, row) in table.iter() {
        if row.marked {
            seeds.push(pid);
        }
        children.entry(row.ppid).or_default().push(pid);
    }
    let mut seen = HashSet::new();
    while let Some(pid) = seeds.pop() {
        if !seen.insert(pid) {
            continue;
        }
        if let Some(row) = table.get(pid)
            && !row.zombie
            && pid != child
            && pid != own
            && pid > 1
        {
            found.add(pid);
            known.set(pid, row.start.clone());
        }
        if let Some(below) = children.get(&pid) {
            seeds.extend(below);
        }
    }
    found.order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(ppid: i64, start: &str) -> Row {
        Row {
            ppid,
            start: start.to_string(),
            zombie: false,
            marked: false,
        }
    }

    #[test]
    fn reads_a_stat_line_whose_comm_holds_parentheses_and_spaces() {
        let stat = b"4242 (a (b) c) S 17 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10 0 0\n";
        let read = linux_row(stat, true);
        assert_eq!(read.ppid, 17);
        assert_eq!(read.start, "987654");
        assert!(!read.zombie);
        assert!(read.marked);
        assert!(linux_row(b"1 (x) Z 0", false).zombie);
        assert_eq!(linux_row(b"1 (x) S", false).ppid, NOT_A_PID);
        assert_eq!(linux_row(b"1 (x) S", false).start, "");
    }

    #[test]
    fn finds_a_variable_only_whole() {
        let environ = b"A=1\0EO_SUPERVISED_SERVER=1-x\0B=2";
        assert!(environ_holds(environ, b"EO_SUPERVISED_SERVER=1-x"));
        assert!(environ_holds(environ, b"B=2"));
        assert!(!environ_holds(environ, b"EO_SUPERVISED_SERVER=1-"));
        assert!(!environ_holds(
            b"XEO_SUPERVISED_SERVER=1-x",
            b"EO_SUPERVISED_SERVER=1-x"
        ));
    }

    #[test]
    fn reads_ps_lines_as_the_file_matches_them() {
        let (pid, read) =
            darwin_row("  501   1 Ss   Mon Jan  1 10:00:00 2026  ").unwrap_or_default();
        assert_eq!(pid, 501);
        assert_eq!(read, row(1, "Mon Jan  1 10:00:00 2026"));
        assert!(darwin_row("  7   1 Z+ Tue").is_some_and(|(_, read)| read.zombie));
        assert!(darwin_row("x 1 S y").is_none());
        assert!(darwin_row("1 2 S").is_none());
        assert_eq!(darwin_pid(" 12 /bin/sh A=1"), Some(12));
        assert_eq!(darwin_pid("12"), None);
        assert!(darwin_line_holds(
            "12 node EO_SUPERVISED_SERVER=9-z",
            "EO_SUPERVISED_SERVER=9-z"
        ));
        assert!(!darwin_line_holds(
            "12 node EO_SUPERVISED_SERVER=9-zz",
            "EO_SUPERVISED_SERVER=9-z"
        ));
    }

    impl Default for Row {
        fn default() -> Self {
            row(0, "")
        }
    }

    #[test]
    fn walks_the_tree_from_the_child_the_remembered_and_the_marked() {
        let mut table = Table::default();
        table.insert(100, row(50, "s100")); // the child
        table.insert(101, row(100, "s101"));
        table.insert(102, row(101, "s102"));
        table.insert(200, row(1, "s200")); // remembered, re-parented
        table.insert(201, row(200, "s201"));
        table.insert(
            300,
            Row {
                marked: true,
                ..row(1, "s300")
            },
        );
        table.insert(
            400,
            Row {
                zombie: true,
                ..row(100, "s400")
            },
        );
        table.insert(500, row(1, "s500")); // a stranger
        table.insert(600, row(1, "new")); // a reused pid
        table.insert(50, row(1, "s50")); // this process
        let mut known = Known::default();
        known.set(200, "s200".to_string());
        known.set(600, "old".to_string());

        let mut found = descendants(Some(&table), &[], 100, true, 50, &mut known);
        found.sort_unstable();
        assert_eq!(found, vec![101, 102, 200, 201, 300]);
        assert!(known.starts.contains_key(&102));

        // Once the child has exited, only what was remembered and what is marked are seeds.
        let mut after = descendants(Some(&table), &[7, 100, 50], 100, false, 50, &mut known);
        after.sort_unstable();
        assert_eq!(after, vec![7, 101, 102, 200, 201, 300]);

        // An unreadable table leaves what the cgroup says.
        assert_eq!(
            descendants(None, &[9, 100], 100, true, 50, &mut known),
            vec![9]
        );
    }
}
