//! The developer pack's Jira channels in Rust (`rust/eo-pack-developer/src/jira`, rust/W8.md P4),
//! against the TypeScript backend's (`ported-jira.json`, recorded by
//! apps/desktop/src/main/shell/ported.jira.test.ts): one story — sites saved, refused, listed and
//! removed, a repository connected, tested, configured and disconnected, the picker's search and
//! preview, a pull asked for by hand, the outbox's depth, `jira:import` (W8 LD-2) and
//! `items.deleteJiraIssue` — each step's answer, the requests Jira received, the pushes and what
//! it left (the rows and the token files) held to the TypeScript's.
//!
//! The fake Jira is served here as `testing/fakeJira.ts` serves it: the recording's routes, the
//! first one with answers left answering, anything else a 404 in Jira's own shape. Ids either side
//! mints are named by the order they are first met, on each side, so a fresh id is held to being
//! fresh and to being used where the TypeScript used it.

use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use base64::Engine;
use eo_pack_developer::jira::channels;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::common;

/// The headers the fake records, in its order (`RECORDED_HEADERS`).
const RECORDED_HEADERS: [&str; 8] = [
    "authorization",
    "accept",
    "content-type",
    "x-atlassian-token",
    "accept-language",
    "sec-fetch-mode",
    "user-agent",
    "content-length",
];

/// The fake Jira: its routes with the answers each has left, and what it received.
struct Fake {
    routes: Vec<(Value, Option<u64>)>,
    requests: Vec<Value>,
}

async fn read_request(
    stream: &mut tokio::net::TcpStream,
) -> Option<(String, String, Vec<(String, String)>, String)> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 8192];
    let head_end = loop {
        if let Some(at) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        bytes.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_owned();
    let path = request_line.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = bytes[head_end + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    Some((
        method,
        path,
        headers,
        String::from_utf8_lossy(&body).into_owned(),
    ))
}

/// Each connection one exchange, answered from the routes.
async fn serve(listener: tokio::net::TcpListener, fake: Arc<Mutex<Fake>>, url: String) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let fake = Arc::clone(&fake);
        let url = url.clone();
        tokio::spawn(async move {
            let Some((method, path, headers, body)) = read_request(&mut stream).await else {
                return;
            };
            let (status, content_type, text) = {
                let mut held = fake.lock().expect("the fake");
                let mut recorded = Map::new();
                for name in RECORDED_HEADERS {
                    if let Some((_, value)) = headers.iter().find(|(header, _)| header == name) {
                        recorded.insert(name.to_owned(), Value::String(value.clone()));
                    }
                }
                held.requests.push(json!({
                    "method": method,
                    "path": path,
                    "headers": recorded,
                    "body": body,
                }));
                let found = held.routes.iter().position(|(route, left)| {
                    route["method"] == method.as_str()
                        && route["path"] == path.as_str()
                        && left.is_none_or(|left| left > 0)
                });
                match found {
                    None => (
                        404,
                        Some("application/json".to_owned()),
                        json!({ "errorMessages": [format!("The fake Jira has no route for {method} {path}")] })
                            .to_string(),
                    ),
                    Some(index) => {
                        if let Some(left) = held.routes[index].1.as_mut() {
                            *left -= 1;
                        }
                        let route = &held.routes[index].0;
                        let status = route["status"].as_u64().unwrap_or(200);
                        if let Some(text) = route["text"].as_str() {
                            let kind = route["contentType"].as_str().unwrap_or("text/plain");
                            (status, Some(kind.to_owned()), text.replace("$FAKE_JIRA", &url))
                        } else if !route["json"].is_null() {
                            (
                                status,
                                Some("application/json".to_owned()),
                                route["json"].to_string().replace("$FAKE_JIRA", &url),
                            )
                        } else {
                            (status, None, String::new())
                        }
                    }
                }
            };
            let mut head = format!("HTTP/1.1 {status} Answered\r\n");
            if let Some(kind) = content_type {
                head.push_str(&format!("content-type: {kind}\r\n"));
            }
            head.push_str(&format!(
                "content-length: {}\r\nconnection: close\r\n\r\n",
                text.len()
            ));
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(text.as_bytes()).await;
            let _ = stream.shutdown().await;
        });
    }
}

fn query(writer: &Writer, sql: &str) -> Value {
    let rows = writer
        .read(|connection| {
            let mut statement = connection.prepare(sql)?;
            let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
            let rows = statement.query_map([], |row| {
                let mut fields = Map::new();
                for (index, name) in names.iter().enumerate() {
                    let value = match row.get::<_, rusqlite::types::Value>(index)? {
                        rusqlite::types::Value::Text(text) => json!(text),
                        rusqlite::types::Value::Integer(number) => json!(number),
                        _ => Value::Null,
                    };
                    fields.insert(name.clone(), value);
                }
                Ok(Value::Object(fields))
            })?;
            rows.collect::<rusqlite::Result<Vec<Value>>>()
        })
        .expect("rows");
    Value::Array(rows)
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn strings(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            into.insert(text.clone());
        }
        Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| strings(item, into)),
        _ => {}
    }
}

/// Every id in `text` that is in neither the arranged rows nor the story's own, named by the order
/// it was first met on this side — whole, or inside a JSON text or a file name.
fn renamed(text: &str, known: &HashSet<String>, names: &mut Vec<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while rest.len() >= 36 {
        let found = (0..=rest.len() - 36)
            .filter(|at| rest.is_char_boundary(*at) && rest.is_char_boundary(at + 36))
            .find(|at| is_uuid(&rest[*at..at + 36]));
        let Some(at) = found else { break };
        let id = &rest[at..at + 36];
        out.push_str(&rest[..at]);
        if known.contains(id) {
            out.push_str(id);
        } else {
            let index = names.iter().position(|name| name == id).unwrap_or_else(|| {
                names.push(id.to_owned());
                names.len() - 1
            });
            out.push_str(&format!("<minted {index}>"));
        }
        rest = &rest[at + 36..];
    }
    out.push_str(rest);
    out
}

fn minted(value: &Value, known: &HashSet<String>, names: &mut Vec<String>) -> Value {
    match value {
        Value::String(text) => Value::String(renamed(text, known, names)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| minted(item, known, names))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), minted(item, known, names)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A recorded payload as this side sends it: the fake's address, and each id the TypeScript
/// minted, whole or inside a statement's text, as the one this side minted in its place.
fn sent(value: &Value, url: &str, theirs: &[String], ours: &[String]) -> Value {
    match value {
        Value::String(text) => {
            let mut text = text.replace("$JIRA", url);
            for (id, mine) in theirs.iter().zip(ours) {
                text = text.replace(id.as_str(), mine);
            }
            Value::String(text)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| sent(item, url, theirs, ours))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), sent(item, url, theirs, ours)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// What this side said, with the fake's address as the recording names it.
fn normalised(value: &Value, url: &str) -> Value {
    let host = url.trim_start_matches("http://");
    serde_json::from_str(
        &value
            .to_string()
            .replace(url, "$JIRA")
            .replace(host, "$JIRA_HOST"),
    )
    .expect("JSON")
}

#[test]
fn the_jira_channels_are_the_typescripts() {
    let recorded = common::fixture("ported-jira.json");
    let connection = common::migrated();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF")
        .expect("foreign keys off");
    common::load(&connection, &recorded["tables"]);
    let pushes = Arc::new(common::Pushes::default());
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1_750_000_000_000)) as _,
            Arc::clone(&pushes) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    writer
        .read(|connection| connection.execute_batch("PRAGMA foreign_keys = OFF"))
        .expect("foreign keys off");
    let store = Rc::new(Store::new(
        Arc::clone(&writer),
        Rc::new(Recorder::default()) as Rc<dyn Announce>,
    ));
    let user_data = std::env::temp_dir().join(format!("eo-ported-jira-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&user_data);
    std::fs::create_dir_all(&user_data).expect("user data");
    eo_core::pack::set_home(eo_core::pack::Home {
        user_data: user_data.clone(),
        keychain: eo_core::link::Keychain {
            scheme: "linux",
            v10: Some(
                base64::engine::general_purpose::STANDARD
                    .encode(eo_core::keychain::kdf::linux_v10()),
            ),
            v11: None,
            backend: "basic_text".into(),
            available: true,
        },
    });
    let credentials = user_data.join("credentials");
    let files = || -> Value {
        let mut names: Vec<String> = std::fs::read_dir(&credentials)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        json!(names)
    };

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let fake = Arc::new(Mutex::new(Fake {
        routes: recorded["routes"]
            .as_array()
            .expect("routes")
            .iter()
            .map(|route| (route.clone(), route["times"].as_u64()))
            .collect(),
        requests: Vec::new(),
    }));
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
        .expect("a loopback port");
    let url = format!(
        "http://127.0.0.1:{}",
        listener.local_addr().expect("its address").port()
    );
    runtime.spawn(serve(listener, Arc::clone(&fake), url.clone()));

    let mut known = HashSet::new();
    strings(&recorded["tables"], &mut known);
    let mut theirs: Vec<String> = Vec::new();
    let mut ours: Vec<String> = Vec::new();
    let steps = recorded["steps"].as_array().expect("steps");
    assert!(steps.len() > 40, "{} steps", steps.len());
    for step in steps {
        let what = step["what"].as_str().expect("what");
        let call = &step["call"];
        // The recording's own ids, met in its calls, are known on both sides.
        let expected = json!({
            "answer": step["answer"],
            "requests": step["requests"],
            "pushes": step["pushes"],
            "left": step["left"],
        });
        let expected = minted(&expected, &known, &mut theirs);
        let call = sent(call, &url, &theirs, &ours);
        drop(std::mem::take(&mut *pushes.0.lock().expect("pushes")));
        fake.lock().expect("the fake").requests.clear();
        let answer = runtime.block_on(async {
            if let Some(channel) = call.get("channel").and_then(Value::as_str) {
                channels::answer(&store, channel, call.get("payload"))
                    .await
                    .unwrap_or_else(|| panic!("{what}: no {channel}"))
            } else if call.get("items").is_some() {
                channels::delete_jira_issue(
                    &store,
                    call["args"]["projectId"].as_str().expect("projectId"),
                    call["args"]["jiraKey"].as_str().expect("jiraKey"),
                )
                .await
                .unwrap_or_else(|error| panic!("{what}: {error}"))
            } else {
                writer
                    .read(|connection| connection.execute_batch(call["sql"].as_str().expect("sql")))
                    .expect("the statement");
                Value::Null
            }
        });
        let requests = std::mem::take(&mut fake.lock().expect("the fake").requests);
        let pushed = std::mem::take(&mut *pushes.0.lock().expect("pushes"));
        let mut left = Map::new();
        for (name, sql) in recorded["queries"].as_object().expect("queries") {
            left.insert(name.clone(), query(&writer, sql.as_str().expect("sql")));
        }
        left.insert("credentials".into(), files());
        let actual = normalised(
            &json!({
                "answer": answer,
                "requests": requests,
                "pushes": if step["pushes"].is_null() { Value::Null } else { Value::Array(pushed) },
                "left": left,
            }),
            &url,
        );
        let actual = minted(&actual, &known, &mut ours);
        for part in ["answer", "requests", "pushes", "left"] {
            assert_eq!(actual[part], expected[part], "{what}: {part}");
        }
    }
    let _ = std::fs::remove_dir_all(&user_data);
}

#[test]
fn every_recorded_channel_is_one_the_pack_answers() {
    let recorded = common::fixture("ported-jira.json");
    let mut seen: VecDeque<&str> = recorded["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .filter_map(|step| step["call"]["channel"].as_str())
        .collect();
    seen.retain(|channel| !channels::CHANNELS.contains(channel));
    assert!(seen.is_empty(), "recorded but not answered: {seen:?}");
    // And every channel the pack answers is recorded.
    for channel in channels::CHANNELS {
        assert!(
            recorded["steps"]
                .as_array()
                .expect("steps")
                .iter()
                .any(|step| step["call"]["channel"] == channel),
            "{channel} is answered but not recorded"
        );
    }
}
