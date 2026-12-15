//! `eo-codex-hook` held to `codexSearchHookCommand.mjs` (rust/W8.md N1): each way a call can go —
//! the listener with something to say, with nothing to say, a stranger's answer, no listener at
//! all, no address — on an ordinary turn and on one that refuses calls, the binary's stdout and
//! exit code compared with the script's, run on Node, byte for byte; and what reached the listener
//! (the token, the payload) the same.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/src/main/providers/codexSearchHookCommand.mjs")
}

/// A listener answering one request with `status` and `body`, as `codex/hook.rs`'s `respond`
/// does; the request it heard is sent back.
fn listener(status: u16, body: Option<&'static str>) -> (String, mpsc::Receiver<String>) {
    let socket = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = socket.local_addr().expect("an address").port();
    let (heard, hear) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = socket.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut request = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = stream.read(&mut chunk).unwrap_or(0);
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&request);
            if let Some(at) = text.find("\r\n\r\n") {
                let length = text[..at]
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                if request.len() >= at + 4 + length {
                    break;
                }
            }
        }
        let reason = if status == 200 { "OK" } else { "Other" };
        let mut head = format!("HTTP/1.1 {status} {reason}\r\nConnection: close\r\n");
        if let Some(body) = body {
            head.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        } else if status != 204 {
            head.push_str("Content-Length: 0\r\n");
        }
        head.push_str("\r\n");
        let _ = stream.write_all(head.as_bytes());
        if let Some(body) = body {
            let _ = stream.write_all(body.as_bytes());
        }
        let _ = heard.send(String::from_utf8_lossy(&request).into_owned());
    });
    (format!("http://127.0.0.1:{port}/"), hear)
}

fn run(program: &mut Command, env: &[(&str, &str)]) -> Output {
    program.env_remove("EO_SEARCH_HOOK_URL");
    program.env_remove("EO_SEARCH_HOOK_TOKEN");
    program.env_remove("EO_SEARCH_HOOK_REFUSES");
    for (name, value) in env {
        program.env(name, value);
    }
    let mut child = program
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("started");
    let mut stdin = child.stdin.take().expect("stdin");
    let _ = stdin.write_all(br#"{"tool_name":"Bash","tool_input":{"command":"grep -r x ."}}"#);
    drop(stdin);
    child.wait_with_output().expect("ended")
}

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_eo-codex-hook"))
}

/// Whether this machine has a Node to run the script, which is the reference, on.
fn node_runs() -> bool {
    Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn the_script() -> Command {
    let mut node = Command::new("node");
    node.arg(script());
    node
}

/// How the listener answers: its status and body, or no listener at all.
type Listening = Option<(u16, Option<&'static str>)>;

/// What the listener heard: its request line, its authorization header and the body.
type Heard = Option<(String, String, String)>;

/// One case run by `program`: its output, and what the listener heard (the parts both send
/// alike).
fn case(program: &mut Command, status: Listening, refuses: bool) -> (Vec<u8>, Option<i32>, Heard) {
    let (url, hear) = match status {
        Some((status, body)) => {
            let (url, hear) = listener(status, body);
            (url, Some(hear))
        }
        // A port nothing listens on.
        None => {
            let socket = TcpListener::bind("127.0.0.1:0").expect("a port");
            let port = socket.local_addr().expect("an address").port();
            drop(socket);
            (format!("http://127.0.0.1:{port}/"), None)
        }
    };
    let mut env = vec![
        ("EO_SEARCH_HOOK_URL", url.as_str()),
        ("EO_SEARCH_HOOK_TOKEN", "t0k"),
    ];
    if refuses {
        env.push(("EO_SEARCH_HOOK_REFUSES", "1"));
    }
    let output = run(program, &env);
    let heard = hear
        .and_then(|hear| hear.recv_timeout(Duration::from_secs(5)).ok())
        .map(|request| {
            let line = request.lines().next().unwrap_or_default().to_owned();
            let authorization = request
                .lines()
                .find(|line| line.to_ascii_lowercase().starts_with("authorization:"))
                .unwrap_or_default()
                .to_owned();
            let body = request
                .split_once("\r\n\r\n")
                .map(|(_, body)| body.to_owned())
                .unwrap_or_default();
            (line, authorization, body)
        });
    (output.stdout, output.status.code(), heard)
}

const SAID: &str =
    r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":"use the index"}}"#;
const REFUSAL: &str = "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"deny\",\"permissionDecisionReason\":\"EO refused this call: it could not check it, and this turn may make only some calls.\"}}";

#[test]
fn the_binary_says_what_the_script_says_in_every_case() {
    let cases: [(Listening, bool, &str); 8] = [
        (Some((200, Some(SAID))), false, SAID),
        (Some((200, Some(SAID))), true, SAID),
        (Some((204, None)), false, ""),
        (Some((204, None)), true, ""),
        (Some((401, None)), false, ""),
        (Some((401, None)), true, REFUSAL),
        (None, false, ""),
        (None, true, REFUSAL),
    ];
    let reference = node_runs();
    for (status, refuses, expected) in cases {
        let (stdout, code, heard) = case(&mut binary(), status, refuses);
        assert_eq!(
            String::from_utf8_lossy(&stdout),
            expected,
            "{status:?} refuses={refuses}"
        );
        assert_eq!(code, Some(0), "{status:?} refuses={refuses}");
        if let Some((line, authorization, body)) = &heard {
            assert_eq!(line, "POST / HTTP/1.1");
            assert_eq!(
                authorization.to_ascii_lowercase(),
                "authorization: bearer t0k"
            );
            assert_eq!(
                body,
                r#"{"tool_name":"Bash","tool_input":{"command":"grep -r x ."}}"#
            );
        }
        if reference {
            let (theirs, their_code, their_heard) = case(&mut the_script(), status, refuses);
            assert_eq!(stdout, theirs, "{status:?} refuses={refuses}: the script");
            assert_eq!(code, their_code);
            assert_eq!(
                heard.map(|(line, auth, body)| (line, auth.to_ascii_lowercase(), body)),
                their_heard.map(|(line, auth, body)| (line, auth.to_ascii_lowercase(), body))
            );
        }
    }
}

#[test]
fn with_no_address_it_says_nothing_or_refuses() {
    let output = run(&mut binary(), &[]);
    assert_eq!(output.stdout, b"");
    assert_eq!(output.status.code(), Some(0));
    let output = run(&mut binary(), &[("EO_SEARCH_HOOK_REFUSES", "1")]);
    assert_eq!(String::from_utf8_lossy(&output.stdout), REFUSAL);
    assert_eq!(output.status.code(), Some(0));
}
