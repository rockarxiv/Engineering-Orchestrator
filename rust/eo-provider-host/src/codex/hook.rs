//! A Codex turn's `PreToolUse` hook (EO-379, EO-732, EO-926; `providers/codexSearchHook.ts`):
//! the listener the hook's command posts each call to, the refusals and the fence it answers
//! with, the broad-search nudge it carries, and how EO learns what marks its own hook trusted.
//!
//! The command Codex runs decides nothing: it carries the payload here and prints the answer.
//! Unpackaged it is still `codexSearchHookCommand.mjs` on EO's Node; a bundle ships it as a binary
//! (`src/bin/eo-codex-hook.rs`, rust/W8.md N1), so an agent's run needs no Node. The judgements that are Node's — which call
//! is a broad search, what the fence makes of a call — are asked of Node, as Claude's hooks ask.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::link::Link;

pub const URL_ENV: &str = "EO_SEARCH_HOOK_URL";
pub const TOKEN_ENV: &str = "EO_SEARCH_HOOK_TOKEN";
pub const REFUSES_ENV: &str = "EO_SEARCH_HOOK_REFUSES";
pub const EVERY_TOOL: &str = "*";
pub const SEARCH_TOOL: &str = "Bash";
const LARGEST_PAYLOAD_BYTES: usize = 1_048_576;
pub const TIMEOUT_SECONDS: u64 = 15;
const PROBE_TIMEOUT: Duration = Duration::from_millis(10_000);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `refusalHookOutput`.
pub fn refusal_output(reason: &str) -> Value {
    json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason } })
}

/// `refusedCall`: what a turn that may make only some calls says of one it may not.
pub fn refused_call(tool: &str, eo_tools: &[String], repository: Option<&str>) -> Option<String> {
    let own = "mcp__eo__";
    if let Some(name) = tool.strip_prefix(own)
        && eo_tools.iter().any(|t| t == name)
    {
        return None;
    }
    if let Some(server) = repository
        && tool.starts_with(&format!("mcp__{server}__"))
    {
        return None;
    }
    if eo_tools.is_empty() && repository.is_none() {
        return Some(format!(
            "EO refused this call: this turn may make no calls. `{tool}` was not run, and nothing it would have done happened."
        ));
    }
    Some(format!(
        "EO refused this call: this turn is a learning review, which may read and write memory and skills and read the repository index, and nothing else. `{tool}` was not run, and nothing it would have done happened."
    ))
}

/// What the hook is for on this turn.
pub struct HookRequest {
    /// The turn's id, by which Node finds its repository server for the nudge.
    pub turn: String,
    /// Whether this turn has a nudge to give: a nudge, and a repository server that answers.
    pub nudging: bool,
    pub repository: Option<String>,
    pub cwd: String,
    /// `refuseCallsExcept`.
    pub refuse_except: Option<Vec<String>>,
    pub fence: Option<Value>,
}

/// One turn's listener (`CodexSearchHook`).
pub struct Hook {
    pub env: Vec<(String, String)>,
    pub matcher: &'static str,
    pending: Arc<Mutex<Vec<Value>>>,
    server: tokio::task::AbortHandle,
    connections: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
}

impl Hook {
    /// `drain`: the interceptions and refusals since the last.
    pub fn drain(&self) -> Vec<Value> {
        std::mem::take(&mut *lock(&self.pending))
    }

    /// `close`: no more answers, every open connection with it.
    pub fn close(&self) {
        self.server.abort();
        for connection in lock(&self.connections).drain(..) {
            connection.abort();
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        self.close();
    }
}

fn token() -> String {
    // 32 random bytes as hex, as `randomBytes(32).toString("hex")` makes.
    (0..4)
        .map(|_| super::uuid::v7().replace('-', "")[16..].to_string())
        .collect::<String>()
}

/// `openCodexSearchHook`: none where there is no command or nothing to do.
pub async fn open(
    request: HookRequest,
    command_path: Option<&str>,
    link: &Arc<Link>,
) -> Result<Option<Hook>, String> {
    let guarding = request.refuse_except.is_some() || request.fence.is_some();
    if command_path.is_none() || (!request.nudging && !guarding) {
        return Ok(None);
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = token();
    let expected = format!("Bearer {token}");
    let pending: Arc<Mutex<Vec<Value>>> = Arc::default();
    let connections: Arc<Mutex<Vec<tokio::task::AbortHandle>>> = Arc::default();
    let shared = Arc::new((request, Arc::clone(&pending), Arc::clone(link), guarding));
    let accepting = Arc::clone(&connections);
    let server = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let shared = Arc::clone(&shared);
            let expected = expected.clone();
            let handle = tokio::spawn(async move {
                let (request, pending, link, guarding) = &*shared;
                let _ = serve(stream, &expected, |body| {
                    answer(body, request, pending, link, *guarding)
                })
                .await;
            });
            lock(&accepting).push(handle.abort_handle());
        }
    })
    .abort_handle();
    let mut env = vec![
        (URL_ENV.to_string(), format!("http://127.0.0.1:{port}/")),
        (TOKEN_ENV.to_string(), token),
    ];
    if guarding {
        env.push((REFUSES_ENV.to_string(), "1".to_string()));
    }
    Ok(Some(Hook {
        env,
        matcher: if guarding { EVERY_TOOL } else { SEARCH_TOOL },
        pending,
        server,
        connections,
    }))
}

/// `hookCommandLine`: the command shipped beside the bundle, run on EO's own Node where it is a
/// script, and by itself where it is the binary (`eo-codex-hook`, rust/W8.md N1).
pub fn command_line(node_path: &str, command_path: &str) -> String {
    let script = [".mjs", ".cjs", ".js"]
        .iter()
        .any(|extension| command_path.ends_with(extension));
    if !script {
        if cfg!(windows) {
            return format!("\"{command_path}\"");
        }
        return format!("'{}'", command_path.replace('\'', "'\\''"));
    }
    if cfg!(windows) {
        return format!("set \"ELECTRON_RUN_AS_NODE=1\" && \"{node_path}\" \"{command_path}\"");
    }
    let quoted = |t: &str| format!("'{}'", t.replace('\'', "'\\''"));
    format!(
        "ELECTRON_RUN_AS_NODE=1 {} {}",
        quoted(node_path),
        quoted(command_path)
    )
}

/// `searchHookEntries`.
pub fn entries(command: &str, matcher: &str) -> Value {
    json!({ "PreToolUse": [{ "matcher": matcher, "hooks": [{ "type": "command", "command": command, "timeout": TIMEOUT_SECONDS }] }] })
}

fn call_id(payload: &Value) -> Value {
    match payload.get("tool_use_id").and_then(Value::as_str) {
        Some(id) if !id.is_empty() => json!(id),
        _ => Value::Null,
    }
}

/// What the listener answers one payload with: null for nothing to say (204).
async fn answer(
    body: String,
    request: &HookRequest,
    pending: &Arc<Mutex<Vec<Value>>>,
    link: &Arc<Link>,
    guarding: bool,
) -> Option<String> {
    let payload: Option<Value> = serde_json::from_str::<Value>(&body)
        .ok()
        .filter(Value::is_object);
    let tool = payload
        .as_ref()
        .and_then(|p| p.get("tool_name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let (Some(payload), Some(tool)) = (
        payload.filter(|p| p.get("hook_event_name").and_then(Value::as_str) == Some("PreToolUse")),
        tool,
    ) else {
        return guarding.then(|| refusal_output("EO refused this call: it could not tell which tool it was, and this turn may make only some calls.").to_string());
    };
    if let Some(except) = &request.refuse_except {
        let repository = if except.is_empty() {
            None
        } else {
            request.repository.as_deref()
        };
        if let Some(refused) = refused_call(&tool, except, repository) {
            return Some(refusal_output(&refused).to_string());
        }
    }
    if let Some(fence) = &request.fence {
        let call_cwd = payload
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .unwrap_or(&request.cwd)
            .to_string();
        let fenced = match link
            .ask(
                "fencedCall",
                json!({ "tool": tool, "input": payload.get("tool_input").cloned().unwrap_or(Value::Null), "fence": fence, "cwd": call_cwd }),
            )
            .await
        {
            Ok(answer) => answer,
            Err(error) => json!({ "rule": "push_unverified", "call": tool, "reason": format!("EO refused this call: its fence could not check it ({error}).") }),
        };
        if !fenced.is_null() {
            let reason = fenced
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            lock(pending).push(json!({ "type": "call_refused", "tool": tool, "callId": call_id(&payload), "rule": fenced.get("rule").cloned().unwrap_or(Value::Null), "call": fenced.get("call").cloned().unwrap_or(Value::Null), "reason": reason }));
            return Some(refusal_output(&reason).to_string());
        }
    }
    if !request.nudging {
        return None;
    }
    let interception = link
        .ask(
            "searchNudge",
            json!({ "turn": request.turn, "tool": tool, "input": payload.get("tool_input").cloned().unwrap_or(Value::Null), "root": request.cwd, "spelling": "codex" }),
        )
        .await
        .ok()
        .filter(|i| !i.is_null())?;
    let nudge = interception.get("nudge").cloned().unwrap_or(Value::Null);
    lock(pending).push(json!({ "type": "search_interception", "tool": tool, "callId": call_id(&payload), "kind": interception.get("kind").cloned().unwrap_or(Value::Null), "needle": interception.get("needle").cloned().unwrap_or(Value::Null), "suggestion": nudge }));
    Some(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": nudge } }).to_string())
}

/// Equal in time whatever they hold (`timingSafeEqual`, after the lengths).
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn respond(stream: &mut TcpStream, status: u16, body: Option<&str>) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        401 => "Unauthorized",
        413 => "Payload Too Large",
        _ => "Bad Request",
    };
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
    stream.write_all(head.as_bytes()).await?;
    if let Some(body) = body {
        stream.write_all(body.as_bytes()).await?;
    }
    stream.shutdown().await
}

/// One request: authorised, its body read within the limit, answered, and the connection
/// closed.
async fn serve<F, Fut>(mut stream: TcpStream, expected: &str, answer: F) -> std::io::Result<()>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Option<String>>,
{
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if buffer.len() > 65_536 {
            return respond(&mut stream, 400, None).await;
        }
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut rest = buffer[head_end + 4..].to_vec();
    let mut lines = head.split("\r\n");
    let method = lines
        .next()
        .and_then(|l| l.split(' ').next())
        .unwrap_or("")
        .to_string();
    let mut authorization = String::new();
    let mut length: Option<usize> = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => authorization = value.to_string(),
            "content-length" => length = value.parse().ok(),
            "transfer-encoding" => chunked = value.eq_ignore_ascii_case("chunked"),
            _ => {}
        }
    }
    if method != "POST" || !same(authorization.as_bytes(), expected.as_bytes()) {
        return respond(&mut stream, 401, None).await;
    }
    let body = if chunked {
        let mut body = Vec::new();
        loop {
            let line_end = loop {
                if let Some(at) = rest.windows(2).position(|w| w == b"\r\n") {
                    break at;
                }
                let read = stream.read(&mut chunk).await?;
                if read == 0 {
                    return Ok(());
                }
                rest.extend_from_slice(&chunk[..read]);
            };
            let size = usize::from_str_radix(
                String::from_utf8_lossy(&rest[..line_end])
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim(),
                16,
            )
            .unwrap_or(0);
            rest.drain(..line_end + 2);
            if size == 0 {
                break;
            }
            if body.len() + size > LARGEST_PAYLOAD_BYTES {
                return respond(&mut stream, 413, None).await;
            }
            while rest.len() < size + 2 {
                let read = stream.read(&mut chunk).await?;
                if read == 0 {
                    return Ok(());
                }
                rest.extend_from_slice(&chunk[..read]);
            }
            body.extend_from_slice(&rest[..size]);
            rest.drain(..size + 2);
        }
        body
    } else {
        let length = length.unwrap_or(0);
        if length > LARGEST_PAYLOAD_BYTES {
            return respond(&mut stream, 413, None).await;
        }
        while rest.len() < length {
            let read = stream.read(&mut chunk).await?;
            if read == 0 {
                break;
            }
            rest.extend_from_slice(&chunk[..read]);
        }
        rest.truncate(length);
        rest
    };
    match answer(String::from_utf8_lossy(&body).into_owned()).await {
        None => respond(&mut stream, 204, None).await,
        Some(said) => respond(&mut stream, 200, Some(&said)).await,
    }
}

/// What marks a hook trusted: the key and hash Codex reports for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Trust {
    pub key: String,
    pub hash: String,
}

impl Trust {
    pub fn read(value: &Value) -> Option<Self> {
        Some(Self {
            key: value.get("key")?.as_str()?.to_string(),
            hash: value.get("hash")?.as_str()?.to_string(),
        })
    }
}

/// `sessionHookTrust`: the one hook Codex lists as given on its command line.
fn session_hook_trust(answer: &Value) -> Option<Trust> {
    let mut found = Vec::new();
    for entry in answer.get("data")?.as_array()? {
        let Some(hooks) = entry.get("hooks").and_then(Value::as_array) else {
            continue;
        };
        for hook in hooks {
            if hook.get("source").and_then(Value::as_str) != Some("sessionFlags") {
                continue;
            }
            let key = hook
                .get("key")
                .and_then(Value::as_str)
                .filter(|k| !k.is_empty());
            let hash = hook
                .get("currentHash")
                .and_then(Value::as_str)
                .filter(|h| !h.is_empty());
            if let (Some(key), Some(hash)) = (key, hash) {
                found.push(Trust {
                    key: key.into(),
                    hash: hash.into(),
                });
            }
        }
    }
    (found.len() == 1).then(|| found.remove(0))
}

/// `probeHookTrust`: Codex asked, in a home of its own, what it makes of the hook.
pub async fn probe_trust(
    executable: &str,
    hooks: &Value,
    node: &crate::node::NodeContext,
    link: &Arc<Link>,
) -> Option<Trust> {
    let tmp = super::lockdown::node_tmpdir(&node.env);
    let home = super::lockdown::temp_directory(&tmp, "eo-codex-hook-probe-").ok()?;
    let mut env = node.env.clone();
    env.insert("CODEX_HOME".into(), json!(home));
    let mut config = serde_json::Map::new();
    config.insert("hooks".into(), hooks.clone());
    let args = super::translate::config_arguments(Some(&config), &serde_json::Map::new()).ok();
    let found = match args {
        None => None,
        Some(args) => {
            let connection = super::app_server::Connection::start(
                super::app_server::Launch {
                    executable,
                    args,
                    env,
                    cwd: &node.cwd,
                    scope: None,
                    fake: None,
                },
                link,
            );
            let listed = tokio::time::timeout(PROBE_TIMEOUT, async {
                connection.initialize(Value::Null).await.ok()?;
                connection
                    .request("hooks/list", Some(json!({ "cwds": [home] })))
                    .await
                    .ok()
            })
            .await
            .ok()
            .flatten();
            connection.close();
            listed.as_ref().and_then(session_hook_trust)
        }
    };
    let _ = std::fs::remove_dir_all(&home);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_as_the_typescript_does() {
        assert!(refused_call("mcp__eo__memory_read", &["memory_read".into()], None).is_none());
        assert!(refused_call("mcp__repo__find", &["memory_read".into()], Some("repo")).is_none());
        assert!(
            refused_call("Bash", &[], None)
                .unwrap()
                .contains("may make no calls")
        );
        assert!(
            refused_call("Bash", &["memory_read".into()], None)
                .unwrap()
                .contains("learning review")
        );
        assert_eq!(
            command_line("/usr/bin/node", "/opt/eo/it's.mjs"),
            "ELECTRON_RUN_AS_NODE=1 '/usr/bin/node' '/opt/eo/it'\\''s.mjs'"
        );
        // The bundle's binary runs by itself: no Node in the command at all.
        if !cfg!(windows) {
            assert_eq!(
                command_line("/usr/bin/node", "/opt/eo/codex-hook/eo-codex-hook"),
                "'/opt/eo/codex-hook/eo-codex-hook'"
            );
        }
    }

    #[tokio::test]
    async fn answers_over_http_and_refuses_strangers() {
        let link = Link::over(tokio::sync::mpsc::unbounded_channel().0);
        let hook = open(
            HookRequest {
                turn: "t".into(),
                nudging: false,
                repository: None,
                cwd: "/w".into(),
                refuse_except: Some(Vec::new()),
                fence: None,
            },
            Some("/opt/eo/hook.mjs"),
            &link,
        )
        .await
        .unwrap()
        .unwrap();
        let url = hook.env[0]
            .1
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string();
        let token = hook.env[1].1.clone();
        let post = |auth: String, body: &'static str| {
            let url = url.clone();
            async move {
                let mut stream = TcpStream::connect(&url).await.unwrap();
                stream.write_all(format!("POST / HTTP/1.1\r\nHost: x\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                let mut said = String::new();
                stream.read_to_string(&mut said).await.unwrap();
                said
            }
        };
        assert!(
            post("Bearer nope".into(), "{}")
                .await
                .starts_with("HTTP/1.1 401")
        );
        let refused = post(
            format!("Bearer {token}"),
            r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"c1"}"#,
        )
        .await;
        assert!(refused.starts_with("HTTP/1.1 200") && refused.contains("may make no calls"));
        hook.close();
    }
}
