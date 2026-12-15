//! `process.stdin.pipe(child.stdin)`: the one direction the supervisor is in the data path of.
//! A straight byte pipe — nothing here parses — so what the backend sends reaches the server as
//! sent; the server's answers, which carry the volume, are inherited and never pass through.

use std::io::{Read, Write};

/// How much a paused stdin holds before Node stops reading it: Node 22's `highWaterMark`.
const PAUSED_HIGH_WATER: usize = 64 * 1024;

/// How the backend's side of the pipe stopped.
pub enum Ended<W> {
    /// EOF, with the server's stdin still open — the caller closes it, at once or after a look.
    /// None where the pipe had already let go of it (`paused`).
    Eof(Option<W>),
    /// Reading failed: `process.stdin`'s `error`, with the server's stdin kept open.
    Failed(Option<W>),
}

/// Relays this process's stdin into `sink` until the backend's side stops, then hands `ended`
/// how; or never calls it, where Node's paused stdin would never say anything again.
///
/// A write the server refuses — its end of the pipe is closed — is Node's pipe unpiping and
/// pausing on its destination's error, and what follows is Node's paused stdin: it is still read,
/// into a buffer nobody drains, until that holds a high-water mark; and its EOF is an `end` only
/// while nothing has been read into it, because the socket asks for `read(0)` at EOF, which ends
/// an empty stream and nothing else. So a backend that went quiet after the write that failed
/// still ends the supervisor at its EOF; one that sent more does not, and the server's own exit,
/// or the parent's pid, has to.
pub fn relay<W: Write>(mut sink: W, ended: impl FnOnce(Ended<W>)) {
    let mut input = std::io::stdin().lock();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => return ended(Ended::Eof(Some(sink))),
            Ok(read) => {
                if sink.write_all(&buffer[..read]).is_err() {
                    drop(sink);
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return ended(Ended::Failed(Some(sink))),
        }
    }
    let mut held = 0usize;
    loop {
        match input.read(&mut buffer) {
            Ok(0) => {
                if held == 0 {
                    ended(Ended::Eof(None));
                }
                return;
            }
            Ok(read) => {
                held += read;
                if held >= PAUSED_HIGH_WATER {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return ended(Ended::Failed(None)),
        }
    }
}
