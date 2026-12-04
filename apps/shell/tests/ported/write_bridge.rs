//! The agent write bridge (rust/eo-core/src/core/mcp/write_bridge.rs, rust/W7D.md S6) against what the
//! TypeScript's minted and answered (`ported-write-bridge.json`, recorded by
//! apps/desktop/src/main/shell/ported.writeBridge.test.ts from `writeBridge.test.ts`'s token cases).
//!
//! Each case's bridges are made on the secrets the recording fixed and served on a real loopback
//! socket. Every credential is minted again and must be the recorded one byte for byte; every
//! request is posted raw, as the `eo` server posts one, and its status and body must be the
//! recorded ones; a bridge that has closed must refuse the connection; and what the handler was
//! asked must be what the TypeScript's handler was asked, in order.

use std::cell::RefCell;
use std::rc::Rc;

use eo_shell::core::mcp::write_bridge::{AgentWriteHandler, LocalFuture, Secret, WriteBridge};
use eo_shell::core::timers::TokioTimers;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::common;

/// The case's handler: what it answers, and what it was asked.
struct Recorded {
    answer: Value,
    asked: RefCell<Vec<Value>>,
}

struct Handler(Rc<Recorded>);

impl AgentWriteHandler for Handler {
    fn handle(
        &self,
        item_id: String,
        request: Value,
        writes: Option<Vec<String>>,
    ) -> LocalFuture<Result<Value, String>> {
        self.0.asked.borrow_mut().push(json!({
            "itemId": item_id,
            "request": request,
            "writes": writes,
        }));
        let answer = self.0.answer.clone();
        Box::pin(async move {
            match answer.get("throws").and_then(Value::as_str) {
                Some(message) => Err(message.to_owned()),
                None => Ok(answer["returns"].clone()),
            }
        })
    }
}

fn secret(hex: &str) -> Secret {
    let mut bytes = [0_u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).expect("hex");
    }
    Secret::of(bytes)
}

/// One request on its own connection: the status and the body, or `None` where nothing listens.
async fn post(
    port: u16,
    method: &str,
    path: &str,
    authorization: Option<&str>,
    body: &str,
) -> Option<(u16, String)> {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .ok()?;
    let mut text = format!("{method} {path} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\n");
    text.push_str("content-type: application/json\r\n");
    if let Some(authorization) = authorization {
        text.push_str(&format!("authorization: {authorization}\r\n"));
    }
    if method != "GET" {
        text.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    text.push_str("connection: close\r\n\r\n");
    if method != "GET" {
        text.push_str(body);
    }
    stream.write_all(text.as_bytes()).await.ok()?;
    let mut buffer = Vec::new();
    stream.read_to_end(&mut buffer).await.ok()?;
    let head_end = buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("a head");
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("a status");
    let chunked = head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    let rest = &buffer[head_end + 4..];
    let body = if chunked {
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
        rest.to_vec()
    };
    Some((status, String::from_utf8(body).expect("utf-8")))
}

async fn replay(case: &Value) {
    let what = case["what"].as_str().unwrap_or_default();
    let recorded = Rc::new(Recorded {
        answer: case["handler"].clone(),
        asked: RefCell::new(Vec::new()),
    });
    let mut bridges: Vec<Rc<WriteBridge>> = Vec::new();
    let mut urls: Vec<String> = Vec::new();
    for hex in case["secrets"].as_array().expect("secrets") {
        let bridge = WriteBridge::new(
            secret(hex.as_str().expect("a secret")),
            Rc::new(Handler(Rc::clone(&recorded))),
        );
        urls.push(bridge.url().await.expect("the bridge binds"));
        bridges.push(bridge);
    }
    let port = |bridge: usize| -> u16 {
        urls[bridge]
            .trim_start_matches("http://127.0.0.1:")
            .split('/')
            .next()
            .and_then(|port| port.parse().ok())
            .expect("a port")
    };
    let named = |value: &Value| -> Value {
        let mut text = value.to_string();
        for (index, url) in urls.iter().enumerate() {
            text = text.replace(url.as_str(), &format!("<bridge#{index}>"));
        }
        serde_json::from_str(&text).expect("JSON")
    };
    for (index, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
        if let Some(asked) = step.get("tokenFor") {
            let bridge = asked["bridge"].as_u64().expect("a bridge") as usize;
            let writes: Option<Vec<String>> = asked.get("writes").map(|writes| {
                writes
                    .as_array()
                    .expect("writes")
                    .iter()
                    .map(|tool| tool.as_str().expect("a tool").to_owned())
                    .collect()
            });
            let address = bridges[bridge]
                .token_for(
                    asked["itemId"].as_str().expect("an item"),
                    writes.as_deref(),
                )
                .await;
            assert_eq!(
                named(&address),
                step["address"],
                "{what}, step {index}: the credential"
            );
        } else if let Some(sent) = step.get("post") {
            let bridge = sent["bridge"].as_u64().expect("a bridge") as usize;
            let answered = post(
                port(bridge),
                sent["method"].as_str().expect("a method"),
                sent["path"].as_str().expect("a path"),
                sent["authorization"].as_str(),
                sent["body"].as_str().expect("a body"),
            )
            .await;
            if step.get("unreachable").is_some() {
                assert!(
                    answered.is_none(),
                    "{what}, step {index}: a bridge that has gone answered"
                );
                continue;
            }
            let (status, body) = answered
                .unwrap_or_else(|| panic!("{what}, step {index}: the bridge did not answer"));
            assert_eq!(
                json!(status),
                step["status"],
                "{what}, step {index}: the status ({body})"
            );
            let body: Value = serde_json::from_str(&body).expect("a JSON answer");
            assert_eq!(body, step["answer"], "{what}, step {index}: the answer");
        } else if let Some(bridge) = step.get("close") {
            bridges[bridge.as_u64().expect("a bridge") as usize]
                .close(&TokioTimers)
                .await;
        } else {
            panic!("{what}, step {index}: a step this replay does not know: {step}");
        }
    }
    assert_eq!(
        Value::Array(recorded.asked.borrow().clone()),
        case["asked"],
        "{what}: what the handler was asked"
    );
}

#[test]
fn the_write_bridge_mints_and_refuses_as_the_typescript_does() {
    let recording = common::fixture("ported-write-bridge.json");
    let cases = recording["cases"].as_array().expect("cases").clone();
    assert!(!cases.is_empty(), "the recording holds no case");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let local = tokio::task::LocalSet::new();
    local.block_on(&runtime, async move {
        for case in &cases {
            replay(case).await;
        }
    });
}
