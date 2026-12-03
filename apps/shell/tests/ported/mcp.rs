//! The core's MCP hosts (rust/eo-core/src/core/mcp, rust/CORE.md W4) against what the TypeScript's served
//! (`ported-mcp.json`, recorded by apps/desktop/src/main/shell/ported.mcp.test.ts): the `mcp:*`
//! channels through the router, and every HTTP exchange a client had with either listener, sent
//! over a real socket to a core that owns `mcp`, its status, the headers a client reads and its
//! body (each server-sent event's data, parsed) held to the recording.
//!
//! A `tools/call` is the backend's to run (`ask mcpTool`): the backend here answers each ask with
//! what the recording says it answers, and the ask itself (audience, client, name, arguments, the
//! gate, the acting agent, where files may be named from) is held to the recording too.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use eo_shell::core::actor::{self, Config as CoreConfig, Core};
use eo_shell::core::bus::Relay;
use eo_shell::core::clock::{Clock, ManualClock};
use eo_shell::core::ids::Sequential;
use eo_shell::core::mcp;
use eo_shell::core::owns::RustOwns;
use eo_shell::link::Keychain;
use eo_shell::ported::store::Store;
use eo_shell::ported::write::{Asked, Pusher, Writer};
use eo_shell::router::{Answer, Request, Router};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::common;

/// The asks the backend is to answer next, and what was asked that the recording did not say.
#[derive(Default)]
struct Backend {
    asks: Mutex<VecDeque<(Value, Value)>>,
    asked: Mutex<Vec<Value>>,
}

struct Told(Arc<Backend>);

impl Pusher for Told {
    fn push(&self, channel: &str, _: Value) {
        panic!("the MCP host pushed {channel}");
    }
    fn effect(&self, effect: Value) {
        panic!("the MCP host announced {effect}");
    }
    fn ask(&self, question: &str, args: Value) -> Asked {
        assert_eq!(question, "mcpTool");
        self.0.asked.lock().expect("asked").push(args);
        let next = self.0.asks.lock().expect("asks").pop_front();
        Box::pin(async move {
            match next {
                Some((_, result)) => Ok(result),
                None => Err("the recording has no ask here".to_owned()),
            }
        })
    }
    fn forward(&self, request: Request) -> Answer {
        panic!("{} reached the backend", request.channel);
    }
}

impl Relay for Told {
    fn effect(&self, effect: Value) {
        Pusher::effect(self, effect);
    }
}

/// The names the recording gives what differs per run, both ways.
#[derive(Default)]
struct Names {
    port: u16,
    admin_port: u16,
    token: String,
    before: Vec<String>,
    leases: Vec<(String, String)>,
    sessions: Vec<(String, String)>,
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(at, c)| {
            if [8, 13, 18, 23].contains(&at) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

impl Names {
    fn real(&self, text: &str) -> String {
        let mut out = text.replace("<admin-port>", &self.admin_port.to_string());
        out = out.replace("<port>", &self.port.to_string());
        for (index, old) in self.before.iter().enumerate() {
            out = out.replace(&format!("<token-before#{}>", index + 1), old);
        }
        out = out.replace("<token>", &self.token);
        for (name, token) in &self.leases {
            out = out.replace(&format!("<admin:{name}>"), token);
        }
        for (name, id) in &self.sessions {
            out = out.replace(name, id);
        }
        out
    }

    fn normal_text(&self, text: &str) -> String {
        let mut out = text.to_owned();
        if !self.token.is_empty() {
            out = out.replace(&self.token, "<token>");
        }
        for (index, old) in self.before.iter().enumerate() {
            out = out.replace(old, &format!("<token-before#{}>", index + 1));
        }
        for (name, token) in &self.leases {
            out = out.replace(token, &format!("<admin:{name}>"));
        }
        for host in ["127.0.0.1", "localhost"] {
            out = out.replace(&format!("{host}:{}", self.port), &format!("{host}:<port>"));
            out = out.replace(
                &format!("{host}:{}", self.admin_port),
                &format!("{host}:<admin-port>"),
            );
        }
        for (name, id) in &self.sessions {
            out = out.replace(id, name);
        }
        out
    }

    fn normal(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.normal_text(text)),
            Value::Number(number)
                if self.port != 0 && number.as_u64() == Some(u64::from(self.port)) =>
            {
                json!("<port>")
            }
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.normal(item)).collect())
            }
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, item)| (key.clone(), self.normal(item)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn real_value(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.real(text)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.real_value(item)).collect())
            }
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, item)| (key.clone(), self.real_value(item)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

struct Exchanged {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

/// One HTTP/1.1 request on its own connection; the head only when `head_only`.
async fn exchange(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: Option<&str>,
    head_only: bool,
) -> Exchanged {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("the listener");
    let mut text = format!("{method} {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(body) = body {
        text.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    text.push_str("connection: close\r\n\r\n");
    if let Some(body) = body {
        text.push_str(body);
    }
    stream.write_all(text.as_bytes()).await.expect("sent");
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 65536];
    let head_end = loop {
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
        let read = stream.read(&mut chunk).await.expect("read");
        assert!(read > 0, "the server closed before its head");
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut rest = buffer[head_end + 4..].to_vec();
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .expect("a status");
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    if head_only {
        return Exchanged {
            status,
            headers,
            body: String::new(),
        };
    }
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    // The connection is closed after the answer: read to the end, then decode.
    loop {
        let read = stream.read(&mut chunk).await.expect("read");
        if read == 0 {
            break;
        }
        rest.extend_from_slice(&chunk[..read]);
    }
    let body = if header("transfer-encoding").is_some_and(|coding| coding.contains("chunked")) {
        let mut out = Vec::new();
        let mut at = 0;
        loop {
            let line_end = at
                + rest[at..]
                    .windows(2)
                    .position(|window| window == b"\r\n")
                    .expect("a chunk size");
            let size =
                usize::from_str_radix(String::from_utf8_lossy(&rest[at..line_end]).trim(), 16)
                    .expect("hex");
            at = line_end + 2;
            if size == 0 {
                break;
            }
            out.extend_from_slice(&rest[at..at + size]);
            at += size + 2;
        }
        out
    } else {
        rest
    };
    Exchanged {
        status,
        headers,
        body: String::from_utf8(body).expect("utf-8"),
    }
}

/// The server-sent events' data, parsed, in order.
fn events(body: &str) -> Vec<Value> {
    body.split("\n\n")
        .filter(|block| block.starts_with("event: message"))
        .map(|block| {
            let data = block
                .lines()
                .find_map(|line| line.strip_prefix("data: "))
                .expect("data");
            serde_json::from_str(data).expect("an event's JSON")
        })
        .collect()
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn both_mcp_hosts_answer_as_the_typescript_does() {
    let recorded = common::fixture("ported-mcp.json");
    let data = std::env::temp_dir().join(format!("eo-ported-mcp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).expect("a data directory");
    let database = common::migrated_file();
    let backend = Arc::new(Backend::default());
    let clock = Arc::new(ManualClock::new(1_800_000_000_000));
    let writer = Arc::new(Writer::new(
        database.clone(),
        Arc::clone(&clock) as Arc<dyn Clock>,
        Arc::new(Told(Arc::clone(&backend))),
    ));
    let keychain = &recorded["keychain"];
    let text = |key: &str| keychain[key].as_str().map(str::to_owned);
    let core = Core::new(CoreConfig {
        owns: RustOwns::of([mcp::NAME]),
        ids: Arc::new(Sequential::new(Arc::clone(&clock) as Arc<dyn Clock>)),
        clock,
        relay: Arc::new(Told(Arc::clone(&backend))),
        subsystems: vec![mcp::install(mcp::Config {
            store: Arc::new(Store::new(database.clone())),
            writer,
            user_data: data.clone(),
            keychain: Keychain {
                scheme: "linux",
                v10: text("v10"),
                v11: text("v11"),
                backend: text("backend").expect("a backend"),
                available: keychain["available"].as_bool().expect("available"),
            },
            version: recorded["version"].as_str().expect("version").to_owned(),
            dispatch: Arc::new(mcp::Routed::default()),
        })],
    });
    let (handle, inbox) = actor::channel();
    let router = mcp::register(Router::default(), &handle);
    let local = tokio::task::LocalSet::new();
    let served = local.spawn_local(actor::serve(Rc::clone(&core), inbox));
    let names = RefCell::new(Names::default());
    let mut mismatches: Vec<String> = Vec::new();
    local
        .run_until(async {
            let endpoint = handle
                .call("core.mcp.adminEndpoint", json!({}))
                .await
                .expect("the admin host");
            let url = endpoint["url"].as_str().expect("an admin url");
            names.borrow_mut().admin_port = url
                .trim_start_matches("http://127.0.0.1:")
                .trim_end_matches("/mcp")
                .parse()
                .expect("a port");
            for (index, step) in recorded["steps"]
                .as_array()
                .expect("steps")
                .iter()
                .enumerate()
            {
                if let Some(channel) = step["channel"].as_str() {
                    let payload = step
                        .get("payload")
                        .map(|payload| names.borrow().real_value(payload));
                    let answer = router
                        .dispatch(
                            Request {
                                window: "main".into(),
                                channel: channel.to_owned(),
                                payload,
                            },
                            &common::Unreachable,
                        )
                        .await;
                    if let Some(listening) = answer["data"]["listeningPort"].as_u64() {
                        names.borrow_mut().port = u16::try_from(listening).expect("a port");
                    }
                    if let Some(token) = answer["data"]["token"].as_str() {
                        let mut names = names.borrow_mut();
                        if !names.token.is_empty() && names.token != token {
                            let old = std::mem::take(&mut names.token);
                            names.before.push(old);
                        }
                        names.token = token.to_owned();
                    }
                    let got = names.borrow().normal(&answer);
                    if std::env::var_os("EO_MCP_TRACE").is_some() {
                        eprintln!("step {index} {channel}: {answer}");
                    }
                    if got != step["result"] {
                        mismatches.push(format!(
                            "step {index} {channel}: {got}\n  want {}",
                            step["result"]
                        ));
                    }
                    continue;
                }
                if let Some(lease) = step["lease"].as_str() {
                    let token = mcp::token::new_token();
                    let mut args = json!({ "token": token });
                    for key in ["agentId", "directory"] {
                        if let Some(value) = step.get(key) {
                            args[key] = value.clone();
                        }
                    }
                    handle
                        .call("core.mcp.adminLease", args)
                        .await
                        .expect("leased");
                    names.borrow_mut().leases.push((lease.to_owned(), token));
                    continue;
                }
                if let Some(release) = step["release"].as_str() {
                    let token = names
                        .borrow()
                        .leases
                        .iter()
                        .find(|(name, _)| name == release)
                        .map(|(_, token)| token.clone())
                        .expect("a lease");
                    handle
                        .call("core.mcp.adminRelease", json!({ "token": token }))
                        .await
                        .expect("released");
                    continue;
                }
                let request = &step["request"];
                let host = request["host"].as_str().expect("host");
                let port = if host == "admin" {
                    names.borrow().admin_port
                } else {
                    names.borrow().port
                };
                let headers: Vec<(String, String)> = request["headers"]
                    .as_object()
                    .expect("headers")
                    .iter()
                    .map(|(name, value)| {
                        (
                            name.clone(),
                            names.borrow().real(value.as_str().expect("a header")),
                        )
                    })
                    .collect();
                let body = request["body"]
                    .as_str()
                    .map(|body| names.borrow().real(body));
                {
                    let mut queue = backend.asks.lock().expect("asks");
                    queue.clear();
                    for ask in step["asks"].as_array().into_iter().flatten() {
                        queue.push_back((
                            ask["args"].clone(),
                            names.borrow().real_value(&ask["result"]),
                        ));
                    }
                }
                let method = request["method"].as_str().expect("method");
                let head_only = method == "GET" && step["status"] == 200;
                let answered = exchange(
                    port,
                    method,
                    request["path"].as_str().expect("path"),
                    &headers,
                    body.as_deref(),
                    head_only,
                )
                .await;
                if let Some((_, id)) = answered
                    .headers
                    .iter()
                    .find(|(name, _)| name == "mcp-session-id")
                    && is_uuid(id)
                {
                    let mut names = names.borrow_mut();
                    if !names.sessions.iter().any(|(_, known)| known == id) {
                        let name = format!("<session#{}>", names.sessions.len() + 1);
                        names.sessions.push((name, id.clone()));
                    }
                }
                let mut got = json!({ "status": answered.status });
                let mut picked = serde_json::Map::new();
                for name in [
                    "content-type",
                    "cache-control",
                    "mcp-session-id",
                    "www-authenticate",
                ] {
                    if let Some((_, value)) = answered.headers.iter().find(|(key, _)| key == name) {
                        picked.insert(name.into(), json!(names.borrow().normal_text(value)));
                    }
                }
                got["headers"] = Value::Object(picked);
                let mut want = json!({ "status": step["status"], "headers": step["headers"] });
                if step.get("events").is_some() {
                    got["events"] = names.borrow().normal(&json!(events(&answered.body)));
                    want["events"] = step["events"].clone();
                } else {
                    got["body"] = json!(names.borrow().normal_text(&answered.body));
                    want["body"] = step["body"].clone();
                }
                let asked: Vec<Value> = backend.asked.lock().expect("asked").drain(..).collect();
                got["asks"] = names.borrow().normal(&json!(asked));
                want["asks"] = json!(
                    step["asks"]
                        .as_array()
                        .map(|asks| asks
                            .iter()
                            .map(|ask| ask["args"].clone())
                            .collect::<Vec<_>>())
                        .unwrap_or_default()
                );
                if got != want {
                    let shown = |value: &Value| {
                        let text = value.to_string();
                        if text.len() > 1500 {
                            format!("{}…", &text[..1500])
                        } else {
                            text
                        }
                    };
                    mismatches.push(format!(
                        "step {index} {host} {method}: {}\n  want {}",
                        shown(&got),
                        shown(&want)
                    ));
                }
            }
        })
        .await;
    drop(router);
    drop(handle);
    let _ = local.run_until(served).await;
    let _ = std::fs::remove_file(&database);
    let _ = std::fs::remove_dir_all(&data);
    assert!(
        mismatches.is_empty(),
        "{} steps differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
