//! The Windows holder's look at the process table (EO-502): `look` inside `windowsHolder` in
//! `superviseStdioServer.mjs`, as a pure function of the listing PowerShell printed, so it can be
//! held to the file's own walk anywhere — it is not Windows-specific, only what feeds it is.

use std::collections::HashMap;

/// `(BigInt(Math.floor(ms)) + 11644473600000n) * 10000n`: a Windows FILETIME for a JavaScript time.
pub fn file_time(ms: i128) -> i128 {
    (ms + 11_644_473_600_000) * 10_000
}

/// One `pid ppid FILETIME` line: `^\s*(\d+)\s+(\d+)\s+(\d+)\s*$`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line {
    pid: i64,
    ppid: i64,
    start: i128,
}

fn read_line(line: &str) -> Option<Line> {
    let mut words = line.split_whitespace();
    let numbers: Vec<&str> = words.by_ref().take(3).collect();
    if numbers.len() != 3 || words.next().is_some() {
        return None;
    }
    if !numbers
        .iter()
        .all(|word| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    Some(Line {
        pid: numbers[0].parse().unwrap_or(i64::MAX),
        ppid: numbers[1].parse().unwrap_or(i64::MAX),
        start: numbers[2].parse().unwrap_or(i128::MAX),
    })
}

/// Every process of the tree a look has found, the server included: pid → creation time, in the
/// order first found.
#[derive(Debug, Default)]
pub struct Known {
    order: Vec<i64>,
    starts: HashMap<i64, i128>,
}

impl Known {
    fn get(&self, pid: i64) -> Option<i128> {
        self.starts.get(&pid).copied()
    }

    fn set(&mut self, pid: i64, start: i128) {
        if self.starts.insert(pid, start).is_none() {
            self.order.push(pid);
        }
    }
}

/// What the server is known by: its pid, and the window its creation falls in until a look has
/// seen it.
#[derive(Clone, Copy, Debug)]
pub struct Server {
    pub pid: i64,
    pub spawned_after: i128,
    pub spawned_before: i128,
}

/// The tree as `listing` says it is now, from the server and every process ever seen in it.
///
/// A process's children are those created after it; where its pid now names somebody else,
/// only those created before that somebody was. Never `own` (the holder), never a pid of 4 or
/// below. Remembers what it finds in `known`.
pub fn look(listing: &str, server: Server, own: i64, known: &mut Known) -> Vec<i64> {
    let mut rows: HashMap<i64, Line> = HashMap::new();
    let mut children: HashMap<i64, Vec<Line>> = HashMap::new();
    for line in listing.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some(row) = read_line(line) else { continue };
        rows.insert(row.pid, row);
        children.entry(row.ppid).or_default().push(row);
    }
    let mut found: Vec<(i64, i128)> = Vec::new();
    let has = |found: &[(i64, i128)], pid: i64| found.iter().any(|(seen, _)| *seen == pid);
    // [pid, created no earlier than, created before (or none)].
    let mut queue: Vec<(i64, i128, Option<i128>)> = Vec::new();
    let seed = |found: &mut Vec<(i64, i128)>,
                queue: &mut Vec<(i64, i128, Option<i128>)>,
                pid: i64,
                start: i128,
                is_it: &dyn Fn(i128) -> bool| {
        match rows.get(&pid) {
            Some(row) if is_it(row.start) => {
                if let Some(entry) = found.iter_mut().find(|(seen, _)| *seen == pid) {
                    entry.1 = row.start;
                } else {
                    found.push((pid, row.start));
                }
                queue.push((pid, row.start, None));
            }
            row => queue.push((pid, start, row.map(|row| row.start))),
        }
    };
    let server_start = known.get(server.pid);
    let window = |start: i128| match server_start {
        None => start >= server.spawned_after && start <= server.spawned_before,
        Some(known_start) => start == known_start,
    };
    seed(
        &mut found,
        &mut queue,
        server.pid,
        server_start.unwrap_or(server.spawned_after),
        &window,
    );
    for &pid in &known.order {
        if pid == server.pid {
            continue;
        }
        if let Some(start) = known.get(pid) {
            seed(&mut found, &mut queue, pid, start, &move |now| now == start);
        }
    }
    while let Some((pid, from, until)) = queue.pop() {
        for row in children.get(&pid).map(Vec::as_slice).unwrap_or_default() {
            if row.start < from || until.is_some_and(|until| row.start >= until) {
                continue;
            }
            if row.pid == own || row.pid <= 4 || has(&found, row.pid) {
                continue;
            }
            found.push((row.pid, row.start));
            queue.push((row.pid, row.start, None));
        }
    }
    for &(pid, start) in &found {
        known.set(pid, start);
    }
    found.into_iter().map(|(pid, _)| pid).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i128 = 133_000_000_000_000_000;

    fn at(ms: i128) -> String {
        (T0 + ms * 10_000).to_string()
    }

    fn server() -> Server {
        Server {
            pid: 10,
            spawned_after: T0 - 10_000_000,
            spawned_before: T0 + 10_000_000,
        }
    }

    #[test]
    fn finds_the_server_by_its_window_and_its_children_created_after_it() {
        let listing = format!(
            "10 2 {}\r\n11 10 {}\r\n12 11 {}\r\n13 10 {}\r\nnot a row\r\n 3 10 {}\r\n",
            at(0),
            at(10),
            at(20),
            at(-100_000),
            at(30)
        );
        let mut known = Known::default();
        let mut found = look(&listing, server(), 99, &mut known);
        found.sort_unstable();
        assert_eq!(found, vec![10, 11, 12]);
        assert_eq!(known.get(10), Some(T0));
    }

    #[test]
    fn follows_a_parent_gone_since_and_never_a_reused_pid() {
        let mut known = Known::default();
        let first = format!("10 2 {}\n11 10 {}\n20 10 {}\n", at(0), at(10), at(20));
        look(&first, server(), 99, &mut known);
        // 11 is gone, and its child names it; 20 now belongs to a process created later, with a
        // child of its own; 99 is the holder.
        let second = format!(
            "12 11 {}\n20 777 {}\n21 20 {}\n99 10 {}\n",
            at(30),
            at(500),
            at(600),
            at(40)
        );
        let mut found = look(&second, server(), 99, &mut known);
        found.sort_unstable();
        assert_eq!(found, vec![12]);
    }

    #[test]
    fn file_time_counts_from_1601() {
        assert_eq!(file_time(0), 116_444_736_000_000_000);
    }
}
