//! `codexSearchHookCommand.mjs` as a binary (rust/W8.md N1): the command Codex runs as EO's
//! `PreToolUse` hook (EO-379, EO-732), shipped in a bundle so that an agent's run needs no Node.
//!
//! **It decides nothing.** Codex spawns it with the tool call on its stdin as JSON; it carries the
//! payload to the listener the provider host opened for this turn (`codex/hook.rs`), which hands
//! it to the judgement the Claude hook asks too, and prints whatever comes back. Nothing here reads
//! `tool_name` or `tool_input`.
//!
//! **It can only ever stay quiet when something goes wrong.** No listener, a refused connection, a
//! slow answer, an answer that is not the expected one: nothing on stdout and exit 0, which Codex
//! reads as a hook with nothing to say — except on a turn that refuses calls
//! (`EO_SEARCH_HOOK_REFUSES=1`, the learning review's fork), where every failure refuses the call
//! and says why, because a refusal that fails open is no refusal. An answer of "nothing to say"
//! (204) is still the listener allowing the call.
//!
//! The script's behaviour, line for line: the same variables, the same five-second bound on the
//! whole and on the request, the same refusal text. Standard library only: one POST over the
//! loopback, `Connection: close`.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::exit;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long the listener is given: the judgement has a deadline of its own, well inside this; this
/// one is for a listener that is not there to answer at all.
const TIMEOUT: Duration = Duration::from_millis(5000);

const REFUSAL: &str = "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"deny\",\"permissionDecisionReason\":\"EO refused this call: it could not check it, and this turn may make only some calls.\"}}";

/// Held by whichever outcome is decided first, until the process exits: a timeout and a failed
/// request can both land, and only one of them may write.
static DECIDED: Mutex<()> = Mutex::new(());

fn refuses() -> bool {
    std::env::var("EO_SEARCH_HOOK_REFUSES").as_deref() == Ok("1")
}

/// Ends the process having written `out` (nothing to say where it is empty), once.
fn end(out: &[u8]) -> ! {
    let _decided = DECIDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(out);
    let _ = stdout.flush();
    exit(0)
}

/// Nothing to say, and the call goes on.
fn allow() -> ! {
    end(b"")
}

/// A failure: quiet on an ordinary turn, and on a turn that refuses calls the call refused.
fn quiet() -> ! {
    if refuses() {
        end(REFUSAL.as_bytes())
    }
    allow()
}

fn non_empty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// `http://host[:port][/path]`: what the listener's address is. Anything else cannot be asked.
fn parse(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (authority, 80),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_owned(), port, path.to_owned()))
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then_some(value.trim())
    })
}

/// A chunked body, decoded; None where it is not one.
fn unchunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = body.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&body[..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        body = &body[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

/// The listener's status and body, or None for anything that went wrong on the way.
fn post(url: &str, token: &str, body: &[u8], deadline: Instant) -> Option<(u16, Vec<u8>)> {
    let (host, port, path) = parse(url)?;
    let left = || deadline.checked_duration_since(Instant::now());
    let address = (host.as_str(), port).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&address, left()?).ok()?;
    stream.set_write_timeout(Some(left()?)).ok()?;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nauthorization: Bearer {token}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(request.as_bytes()).ok()?;
    stream.write_all(body).ok()?;
    let mut answer = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        stream.set_read_timeout(Some(left()?)).ok()?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => answer.extend_from_slice(&chunk[..read]),
            Err(_) => return None,
        }
    }
    let head_end = answer.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&answer[..head_end]).ok()?;
    let status: u16 = head.split(' ').nth(1)?.parse().ok()?;
    let rest = &answer[head_end + 4..];
    let content = if header(head, "transfer-encoding")
        .is_some_and(|value| value.eq_ignore_ascii_case("chunked"))
    {
        unchunk(rest)?
    } else if let Some(length) = header(head, "content-length") {
        rest.get(..length.parse::<usize>().ok()?)?.to_vec()
    } else {
        rest.to_vec()
    };
    Some((status, content))
}

fn main() {
    let deadline = Instant::now() + TIMEOUT;
    let (Some(url), Some(token)) = (
        non_empty("EO_SEARCH_HOOK_URL"),
        non_empty("EO_SEARCH_HOOK_TOKEN"),
    ) else {
        quiet()
    };
    // The whole is bounded too: a stdin that never ends is a tool call left waiting.
    std::thread::spawn(|| {
        std::thread::sleep(TIMEOUT);
        quiet()
    });
    let mut body = Vec::new();
    if std::io::stdin().read_to_end(&mut body).is_err() {
        quiet()
    }
    match post(&url, &token, &body, deadline) {
        // 204 is "not a broad search" (or a call the turn may make); 200 is the one status with
        // something to say; anything else is a listener that is not EO's or not well.
        Some((204, _)) => allow(),
        Some((200, answer)) => end(&answer),
        _ => quiet(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listeners_kind_of_address_is_asked() {
        assert_eq!(
            parse("http://127.0.0.1:4321/"),
            Some(("127.0.0.1".into(), 4321, "/".into()))
        );
        assert_eq!(
            parse("http://localhost"),
            Some(("localhost".into(), 80, "/".into()))
        );
        assert_eq!(parse("https://127.0.0.1:4321/"), None);
        assert_eq!(parse("http://:1/"), None);
    }

    #[test]
    fn a_chunked_answer_is_read_whole() {
        assert_eq!(
            unchunk(b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").as_deref(),
            Some(&b"abcde"[..])
        );
        assert_eq!(unchunk(b"5\r\nab"), None);
    }
}
