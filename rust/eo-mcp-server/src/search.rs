//! `searchOffsets`: a pattern run over some bodies somewhere it can be stopped dead.
//!
//! `eoServer.mjs` runs the match in a worker thread and terminates it after two seconds, because
//! a backtracking engine given `(a+)+$` never finishes and a thread cannot be interrupted. A Rust
//! thread cannot be stopped from outside either, so the match runs in a child process — this same
//! binary, started with `SEARCH_WORKER_ARG` — that is killed when the time is up. Nothing but the
//! pattern and the bodies cross: no database, no item.

use crate::jsstr::JsStr;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The argument that starts this binary as a search worker rather than as the service.
pub const SEARCH_WORKER_ARG: &str = "--eo-mcp-search-worker";

/// `SEARCH_TIMEOUT_MS`.
pub const SEARCH_TIMEOUT: Duration = Duration::from_millis(2_000);

fn put_units(out: &mut Vec<u8>, units: &[u16]) {
    out.extend_from_slice(&u32::try_from(units.len()).unwrap_or(u32::MAX).to_le_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

fn take_u32(input: &[u8], at: &mut usize) -> Option<u32> {
    let bytes = input.get(*at..*at + 4)?;
    *at += 4;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn take_units(input: &[u8], at: &mut usize) -> Option<JsStr> {
    let length = usize::try_from(take_u32(input, at)?).ok()?;
    let bytes = input.get(*at..*at + length.checked_mul(2)?)?;
    *at += length * 2;
    Some(JsStr(
        bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect(),
    ))
}

/// The offsets of the first match in each body, or None where the pattern did not finish within
/// `SEARCH_TIMEOUT` or the worker failed for any other reason.
pub fn search_offsets(pattern: &JsStr, bodies: &[JsStr]) -> Option<Vec<i64>> {
    let started = Instant::now();
    let executable = std::env::current_exe().ok()?;
    let mut child = Command::new(executable)
        .arg(SEARCH_WORKER_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let mut input = Vec::new();
    put_units(&mut input, pattern.units());
    input.extend_from_slice(
        &u32::try_from(bodies.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    for body in bodies {
        put_units(&mut input, body.units());
    }

    let (sender, receiver) = mpsc::channel::<Option<Vec<u8>>>();
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    std::thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&input);
        }
    });
    std::thread::spawn(move || {
        let mut output = Vec::new();
        let read = stdout.map(|mut stdout| stdout.read_to_end(&mut output));
        let _ = sender.send(matches!(read, Some(Ok(_))).then_some(output));
    });

    let remaining = SEARCH_TIMEOUT.saturating_sub(started.elapsed());
    let output = match receiver.recv_timeout(remaining) {
        Ok(output) => output,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    let status = child.wait().ok()?;
    let output = output?;
    if !status.success() {
        return None;
    }
    let offsets: Vec<i64> = output
        .chunks_exact(8)
        .map(|chunk| {
            i64::from_le_bytes([
                chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
            ])
        })
        .collect();
    (offsets.len() == bodies.len()).then_some(offsets)
}

/// The worker's side: read the pattern and the bodies, write each body's offset.
pub fn run_worker() -> i32 {
    let mut input = Vec::new();
    if std::io::stdin().read_to_end(&mut input).is_err() {
        return 1;
    }
    let mut at = 0;
    let Some(pattern) = take_units(&input, &mut at) else {
        return 1;
    };
    let Some(count) = take_u32(&input, &mut at) else {
        return 1;
    };
    let mut bodies = Vec::new();
    for _ in 0..count {
        let Some(body) = take_units(&input, &mut at) else {
            return 1;
        };
        bodies.push(body);
    }
    let Ok(offsets) = crate::regex::search_offsets(&pattern, &bodies) else {
        return 1;
    };
    let mut output = Vec::with_capacity(offsets.len() * 8);
    for offset in offsets {
        output.extend_from_slice(&offset.to_le_bytes());
    }
    let mut stdout = std::io::stdout().lock();
    if stdout
        .write_all(&output)
        .and_then(|()| stdout.flush())
        .is_err()
    {
        return 1;
    }
    0
}
