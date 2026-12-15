//! The protocol host (`mcpHost/server.ts`'s `startProtocolHost`, and under it the MCP SDK's
//! `Server`, `Protocol` and `StreamableHTTPServerTransport` as EO configures them): the checks a
//! request passes before it is answered, the sessions and the slots reserved for them, and the
//! JSON-RPC it speaks, each refusal in the words and the JSON shape the TypeScript answers with.
//!
//! What a client reads is held byte for byte by `apps/shell/tests/fixtures/ported-mcp.json`: the listener's
//! own refusals (`http.ts`, `{jsonrpc, id, error}`), the transport's (`{jsonrpc, error, id}`), the
//! protocol's (`{jsonrpc, id, error}`, `MCP error <code>: …` for an `McpError`, zod's issues for a
//! request its schema refuses) and its answers (`{result, jsonrpc, id}`), every answer to a POST as
//! one server-sent event `event: message\ndata: …\n\n`.
//!
//! `tools/list`, `prompts/*` and `initialize` are answered here from the catalogue the TypeScript
//! wrote out (`catalog.json`). A `tools/call` is the backend's to run: [`Host::run`] asks it
//! (`ask mcpTool`, `mcpHost/remote.ts`) with what only this side knows (the audience, the
//! client's name, the gate, which system agent a turn is and where it may name files from), and
//! its answer, already put through the SDK's `CallToolResultSchema`, is sent as it came.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use super::catalog::{Audience, Catalog};
use super::http::{self, Body, Request, Response};
use crate::core::clock::Clock;
use crate::core::timers::Timers;

/// `MCP_PATH`.
pub const MCP_PATH: &str = "/mcp";
/// `MAX_SESSIONS`.
pub const MAX_SESSIONS: usize = 8;
/// `SESSION_IDLE_MS`.
pub const SESSION_IDLE_MS: i64 = 30 * 60 * 1000;
/// The SDK's `DEFAULT_SSE_KEEP_ALIVE_MS`.
const KEEP_ALIVE_MS: u64 = 15_000;
/// The SDK's `MAX_BATCH_SIZE`.
const MAX_BATCH_SIZE: usize = 100;
/// The SDK's `LATEST_PROTOCOL_VERSION` and `SUPPORTED_PROTOCOL_VERSIONS`.
const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 5] = [
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];

/// A future on the actor.
pub type Local<T> = Pin<Box<dyn Future<Output = T>>>;

/// Who a request is from, by its bearer (`sessionOwner`).
pub type OwnerOf = Rc<dyn Fn(Option<&str>) -> Option<String>>;
/// Which system agent an owner is (`actingAgent`).
pub type AgentOf = Rc<dyn Fn(&str) -> Option<String>>;
/// Where an owner may name files from (`pathsFrom`).
pub type PathsOf = Rc<dyn Fn(Option<&str>) -> Value>;

/// What differs between the two hosts (`ProtocolHostOptions`).
pub struct Options {
    pub audience: Audience,
    /// What the server calls itself at initialize.
    pub name: String,
    pub version: String,
    /// Whether the destructive tools are offered, asked per request.
    pub dangerous: Rc<dyn Fn() -> bool>,
    /// Whether a presented bearer is current (the listener's `token`).
    pub token: Rc<dyn Fn(&str) -> bool>,
    /// Who a request is from, by its bearer, for a host that keeps track (`sessionOwner`).
    pub session_owner: Option<OwnerOf>,
    /// Which system agent an owner is (`actingAgent`).
    pub acting_agent: AgentOf,
    /// Where a call may name files from (`pathsFrom`), asked with the session's owner.
    pub paths_from: PathsOf,
    /// Runs one `tools/call` in the backend: the `ask mcpTool` arguments in, the
    /// `CallToolResult` (or the error the backend threw) out.
    pub run: Rc<dyn Fn(Value) -> Local<Result<Value, String>>>,
    /// A session's id (`randomUUID()`).
    pub session_id: Rc<dyn Fn() -> String>,
    pub clock: Arc<dyn Clock>,
    pub timers: Arc<dyn Timers>,
    pub catalog: &'static Catalog,
}

/// One open stream of server-sent events: what is written to it, until it is dropped.
type Stream = mpsc::UnboundedSender<String>;

/// One session (`Session` with its SDK `Server` and transport).
pub struct Session {
    id: String,
    /// What the client called itself at initialize.
    client: Option<String>,
    owner: Option<String>,
    last_seen: Cell<i64>,
    /// The standalone stream a GET opened, for notifications.
    standalone: RefCell<Option<Stream>>,
    /// Every stream a POST is still answering on, so closing the session ends them.
    streams: RefCell<Vec<Stream>>,
    closed: Cell<bool>,
    /// Woken when the session closes, so nothing keeps one of its streams open.
    ended: tokio::sync::Notify,
}

impl Session {
    fn close(&self) {
        self.closed.set(true);
        self.ended.notify_waiters();
        self.standalone.borrow_mut().take();
        self.streams.borrow_mut().clear();
    }
}

/// The protocol host: one per listener.
pub struct Host {
    options: Options,
    /// The port the listener bound, for the names a request may use.
    port: Cell<u16>,
    sessions: RefCell<Vec<Rc<Session>>>,
    /// Sessions being opened and not yet in `sessions`.
    reserved: Cell<usize>,
}

/// `allowedNamesFor(port)`.
pub fn allowed_names(port: u16) -> (Vec<String>, Vec<String>) {
    (
        vec![
            format!("127.0.0.1:{port}"),
            format!("localhost:{port}"),
            format!("[::1]:{port}"),
        ],
        vec![
            format!("http://127.0.0.1:{port}"),
            format!("http://localhost:{port}"),
        ],
    )
}

/// `deny(res, status, message, headers)`: `http.ts`'s shape, `{jsonrpc, id, error}`.
fn deny(status: u16, message: &str, extra: &[(&str, &str)]) -> Response {
    let body =
        json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32000, "message": message } });
    Response::json(status, body.to_string(), extra)
}

/// `server.ts`'s own refusals: `{jsonrpc, id, error}` with a code of their own.
fn host_error(status: u16, code: i64, message: &str, extra: &[(&str, &str)]) -> Response {
    let body =
        json!({ "jsonrpc": "2.0", "id": null, "error": { "code": code, "message": message } });
    Response::json(status, body.to_string(), extra)
}

/// The transport's `createJsonErrorResponse`: `{jsonrpc, error, id}`.
fn transport_error(status: u16, code: i64, message: &str) -> Response {
    let body =
        json!({ "jsonrpc": "2.0", "error": { "code": code, "message": message }, "id": null });
    Response::json(status, body.to_string(), &[])
}

/// The bearer a request carries (`presentedToken`): `Bearer <token>`, any case, trimmed.
pub fn presented_token(request: &Request) -> Option<String> {
    let header = request.header("authorization")?.trim();
    let (scheme, rest) = header.split_at(header.find(|c: char| c.is_whitespace())?);
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim_start();
    (!token.is_empty()).then(|| token.to_owned())
}

/// The SSE headers the transport answers a stream with.
fn stream_headers(session: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![
        ("Content-Type".to_owned(), "text/event-stream".to_owned()),
        (
            "Cache-Control".to_owned(),
            "no-cache, no-transform".to_owned(),
        ),
        ("Connection".to_owned(), "keep-alive".to_owned()),
        ("X-Accel-Buffering".to_owned(), "no".to_owned()),
    ];
    if let Some(id) = session {
        headers.push(("mcp-session-id".to_owned(), id.to_owned()));
    }
    headers
}

/// `writeSSEEvent`, without an event id (no event store is configured).
fn event(message: &Value) -> String {
    format!("event: message\ndata: {message}\n\n")
}

impl Host {
    pub fn new(options: Options) -> Rc<Self> {
        Rc::new(Self {
            options,
            port: Cell::new(0),
            sessions: RefCell::new(Vec::new()),
            reserved: Cell::new(0),
        })
    }

    pub fn set_port(&self, port: u16) {
        self.port.set(port);
    }

    /// `sessionCount()`.
    pub fn session_count(&self) -> usize {
        self.sessions.borrow().len()
    }

    /// The handler the listener is served with.
    pub fn handle(self: &Rc<Self>) -> http::Handle {
        let host = Rc::clone(self);
        Rc::new(move |request: Request| {
            let host = Rc::clone(&host);
            Box::pin(async move { host.listen(request).await })
        })
    }

    /// `startListener`'s `handle`: everything that has to be true before the protocol sees it.
    async fn listen(self: Rc<Self>, request: Request) -> Response {
        if !http::is_loopback(request.remote) {
            return deny(403, "Not reachable from there.", &[]);
        }
        let path = request.url.split('?').next().unwrap_or("");
        if path != MCP_PATH || !matches!(request.method.as_str(), "POST" | "GET" | "DELETE") {
            return Response::empty(404);
        }
        let (hosts, origins) = allowed_names(self.port.get());
        match request.header("host") {
            Some(host) if hosts.iter().any(|allowed| allowed == host) => {}
            _ => return deny(403, "Invalid Host header.", &[]),
        }
        if let Some(origin) = request.header("origin")
            && !origins.iter().any(|allowed| allowed == origin)
        {
            return deny(403, "Invalid Origin header.", &[]);
        }
        let presented = presented_token(&request);
        if !presented
            .as_deref()
            .is_some_and(|token| (self.options.token)(token))
        {
            return deny(401, "Unauthorized.", &[("www-authenticate", "Bearer")]);
        }
        let body = if request.method == "POST" {
            if request.body_over {
                return deny(400, "Request body is too large.", &[]);
            }
            if request.body.is_empty() {
                None
            } else {
                match serde_json::from_str::<Value>(&String::from_utf8_lossy(&request.body)) {
                    Ok(value) => Some(value),
                    Err(_) => return deny(400, "Request body is not valid JSON.", &[]),
                }
            }
        } else {
            None
        };
        self.handle_request(request, body, presented).await
    }

    /// `handleRequest`: an existing session's transport, or a new one for an initialize.
    async fn handle_request(
        self: Rc<Self>,
        request: Request,
        body: Option<Value>,
        bearer: Option<String>,
    ) -> Response {
        self.evict_idle();
        let existing = request.header("mcp-session-id").and_then(|id| {
            self.sessions
                .borrow()
                .iter()
                .find(|session| session.id == id)
                .cloned()
        });
        if let Some(session) = existing {
            session.last_seen.set(self.options.clock.now_ms());
            return self.transport(&session, &request, body, false);
        }
        if !body.as_ref().is_some_and(is_initialize_request) {
            return host_error(
                404,
                -32001,
                "No such MCP session. Send an initialize request to start one.",
                &[],
            );
        }
        let owner = match &self.options.session_owner {
            Some(owner_of) => match owner_of(bearer.as_deref()) {
                Some(owner) => Some(owner),
                None => {
                    return host_error(
                        401,
                        -32000,
                        "Unauthorized.",
                        &[("www-authenticate", "Bearer")],
                    );
                }
            },
            None => None,
        };
        if self.sessions.borrow().len() + self.reserved.get() >= MAX_SESSIONS {
            return host_error(
                503,
                -32000,
                &format!("EO is already serving {MAX_SESSIONS} MCP sessions."),
                &[],
            );
        }
        self.reserved.set(self.reserved.get() + 1);
        let client = client_name(body.as_ref());
        let session = Rc::new(Session {
            id: String::new(),
            client,
            owner: owner.clone(),
            last_seen: Cell::new(self.options.clock.now_ms()),
            standalone: RefCell::new(None),
            streams: RefCell::new(Vec::new()),
            closed: Cell::new(false),
            ended: tokio::sync::Notify::new(),
        });
        let response = self.transport(&session, &request, body, true);
        self.reserved.set(self.reserved.get().saturating_sub(1));
        // Let go of while the handshake was in flight (EO-444).
        if let Some(owner) = owner
            && let Some(owner_of) = &self.options.session_owner
            && owner_of(bearer.as_deref()).as_deref() != Some(owner.as_str())
            && let Some(id) = response
                .headers
                .iter()
                .find(|(name, _)| name == "mcp-session-id")
                .map(|(_, id)| id.clone())
        {
            self.drop_session(&id);
        }
        response
    }

    /// `evictIdleSessions()`.
    fn evict_idle(&self) {
        let cutoff = self.options.clock.now_ms() - SESSION_IDLE_MS;
        let idle: Vec<String> = self
            .sessions
            .borrow()
            .iter()
            .filter(|session| session.last_seen.get() < cutoff)
            .map(|session| session.id.clone())
            .collect();
        for id in idle {
            self.drop_session(&id);
        }
    }

    fn drop_session(&self, id: &str) {
        let dropped = {
            let mut sessions = self.sessions.borrow_mut();
            let at = sessions.iter().position(|session| session.id == id);
            at.map(|at| sessions.remove(at))
        };
        if let Some(session) = dropped {
            session.close();
        }
    }

    /// `closeSessionsOf(owner)`: how many there were.
    pub fn close_sessions_of(&self, owner: &str) -> usize {
        let owned: Vec<String> = self
            .sessions
            .borrow()
            .iter()
            .filter(|session| session.owner.as_deref() == Some(owner))
            .map(|session| session.id.clone())
            .collect();
        for id in &owned {
            self.drop_session(id);
        }
        owned.len()
    }

    /// `close()`: every session gone.
    pub fn close(&self) {
        let open: Vec<Rc<Session>> = self.sessions.borrow_mut().drain(..).collect();
        for session in open {
            session.close();
        }
    }

    /// `notifyToolsChanged()`: `notifications/tools/list_changed` on every session's standalone
    /// stream, where it has one.
    pub fn notify_tools_changed(&self) {
        let message = json!({ "method": "notifications/tools/list_changed", "jsonrpc": "2.0" });
        for session in self.sessions.borrow().iter() {
            let mut standalone = session.standalone.borrow_mut();
            if let Some(stream) = standalone.as_ref()
                && stream.send(event(&message)).is_err()
            {
                standalone.take();
            }
        }
    }

    /// The transport's `handleRequest`, for a session (`opening` while its initialize is read).
    fn transport(
        self: &Rc<Self>,
        session: &Rc<Session>,
        request: &Request,
        body: Option<Value>,
        opening: bool,
    ) -> Response {
        if session.closed.get() {
            return transport_error(404, -32001, "Session not found");
        }
        match request.method.as_str() {
            "POST" => self.post(session, request, body, opening),
            "GET" => self.get(session, request),
            _ => self.delete(session, request),
        }
    }

    /// `validateSession` and `validateProtocolVersion`, for a request on an open session.
    fn validate(session: &Session, request: &Request, opened: bool) -> Option<Response> {
        if !opened {
            return Some(transport_error(
                400,
                -32000,
                "Bad Request: Server not initialized",
            ));
        }
        match request.header("mcp-session-id") {
            None | Some("") => {
                return Some(transport_error(
                    400,
                    -32000,
                    "Bad Request: Mcp-Session-Id header is required",
                ));
            }
            Some(id) if id != session.id => {
                return Some(transport_error(404, -32001, "Session not found"));
            }
            Some(_) => {}
        }
        if let Some(version) = request.header("mcp-protocol-version")
            && !SUPPORTED_PROTOCOL_VERSIONS.contains(&version)
        {
            return Some(transport_error(
                400,
                -32000,
                &format!(
                    "Bad Request: Unsupported protocol version: {version} (supported versions: {})",
                    SUPPORTED_PROTOCOL_VERSIONS.join(", ")
                ),
            ));
        }
        None
    }

    fn post(
        self: &Rc<Self>,
        session: &Rc<Session>,
        request: &Request,
        body: Option<Value>,
        opening: bool,
    ) -> Response {
        let accept = request.header("accept").unwrap_or("");
        if !accept.contains("application/json") || !accept.contains("text/event-stream") {
            return transport_error(
                406,
                -32000,
                "Not Acceptable: Client must accept both application/json and text/event-stream",
            );
        }
        if !is_json_content_type(request.header("content-type")) {
            return transport_error(
                415,
                -32000,
                "Unsupported Media Type: Content-Type must be application/json",
            );
        }
        // An empty body reaches the transport as nothing parsed, and its own read of a stream
        // already consumed is empty: `JSON.parse("")`.
        let Some(raw) = body else {
            return transport_error(400, -32700, "Parse error: Invalid JSON");
        };
        let messages: Vec<Value> = match raw {
            Value::Array(batch) => {
                if batch.len() > MAX_BATCH_SIZE {
                    return transport_error(
                        400,
                        -32600,
                        &format!(
                            "Invalid Request: Batch must not exceed {MAX_BATCH_SIZE} messages"
                        ),
                    );
                }
                batch
            }
            single => vec![single],
        };
        if !messages.iter().all(is_jsonrpc_message) {
            return transport_error(400, -32700, "Parse error: Invalid JSON-RPC message");
        }
        let initializing = messages.iter().any(is_initialize_request);
        let mut session = Rc::clone(session);
        if initializing {
            if !opening {
                return transport_error(400, -32600, "Invalid Request: Server already initialized");
            }
            if messages.len() > 1 {
                return transport_error(
                    400,
                    -32600,
                    "Invalid Request: Only one initialization request is allowed",
                );
            }
            // `onsessioninitialized`: in the map now, before anything is answered.
            let opened = Rc::new(Session {
                id: (self.options.session_id)(),
                client: session.client.clone(),
                owner: session.owner.clone(),
                last_seen: Cell::new(self.options.clock.now_ms()),
                standalone: RefCell::new(None),
                streams: RefCell::new(Vec::new()),
                closed: Cell::new(false),
                ended: tokio::sync::Notify::new(),
            });
            self.sessions.borrow_mut().push(Rc::clone(&opened));
            session = opened;
        } else if let Some(refusal) = Self::validate(&session, request, !opening) {
            return refusal;
        }
        let requests: Vec<Value> = messages.into_iter().filter(is_jsonrpc_request).collect();
        if requests.is_empty() {
            // Notifications and responses: nothing EO answers.
            return Response::empty(202);
        }
        let (stream, events) = mpsc::unbounded_channel::<String>();
        session.streams.borrow_mut().push(stream.clone());
        let left = Rc::new(Cell::new(requests.len()));
        let done = Rc::new(tokio::sync::Notify::new());
        for message in requests {
            let host = Rc::clone(self);
            let session = Rc::clone(&session);
            let stream = stream.clone();
            let left = Rc::clone(&left);
            let done = Rc::clone(&done);
            let answer = host.answer(&session, message);
            tokio::task::spawn_local(async move {
                let answer = answer.await;
                let _ = stream.send(event(&answer));
                left.set(left.get().saturating_sub(1));
                if left.get() == 0 {
                    // Every answer sent: the stream ends.
                    session
                        .streams
                        .borrow_mut()
                        .retain(|open| !open.same_channel(&stream));
                    done.notify_one();
                }
            });
        }
        self.keep_alive(&session, stream, Some(done));
        Response {
            status: 200,
            headers: stream_headers(Some(&session.id)),
            body: Body::Stream(events),
        }
    }

    fn get(self: &Rc<Self>, session: &Rc<Session>, request: &Request) -> Response {
        if !request
            .header("accept")
            .is_some_and(|accept| accept.contains("text/event-stream"))
        {
            return transport_error(
                406,
                -32000,
                "Not Acceptable: Client must accept text/event-stream",
            );
        }
        if let Some(refusal) = Self::validate(session, request, true) {
            return refusal;
        }
        let mut standalone = session.standalone.borrow_mut();
        if standalone
            .as_ref()
            .is_some_and(|stream| !stream.is_closed())
        {
            return transport_error(
                409,
                -32000,
                "Conflict: Only one SSE stream is allowed per session",
            );
        }
        let (stream, events) = mpsc::unbounded_channel::<String>();
        *standalone = Some(stream.clone());
        drop(standalone);
        self.keep_alive(session, stream, None);
        Response {
            status: 200,
            headers: stream_headers(Some(&session.id)),
            body: Body::Stream(events),
        }
    }

    fn delete(self: &Rc<Self>, session: &Rc<Session>, request: &Request) -> Response {
        if let Some(refusal) = Self::validate(session, request, true) {
            return refusal;
        }
        // `onsessionclosed`, then the transport closed.
        self.drop_session(&session.id);
        Response::empty(200)
    }

    /// `: keepalive` every fifteen seconds on an open stream, until the client goes or, for a
    /// POST's stream, its last answer is sent (`done`): then the timer is cleared, as the SDK
    /// clears its interval, and the stream's sender here is let go so the stream can end.
    fn keep_alive(
        &self,
        session: &Rc<Session>,
        stream: Stream,
        done: Option<Rc<tokio::sync::Notify>>,
    ) {
        let timers = Arc::clone(&self.options.timers);
        let session = Rc::clone(session);
        tokio::task::spawn_local(async move {
            loop {
                if session.closed.get() {
                    return;
                }
                let slept = timers.sleep(KEEP_ALIVE_MS);
                let finished = async {
                    match &done {
                        Some(done) => done.notified().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    () = slept => {}
                    () = stream.closed() => return,
                    () = finished => return,
                    () = session.ended.notified() => return,
                }
                if stream.send(": keepalive\n\n".to_owned()).is_err() {
                    return;
                }
            }
        });
    }

    /// One JSON-RPC request, answered as `Protocol._onrequest` answers it.
    fn answer(self: &Rc<Self>, session: &Rc<Session>, message: Value) -> Local<Value> {
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let params = message.get("params").cloned();
        let ready = |outcome: Result<Value, (i64, String)>| -> Local<Value> {
            Box::pin(std::future::ready(respond(&id, outcome)))
        };
        let catalog = self.options.catalog;
        match method.as_str() {
            "initialize" => {
                let requested = params
                    .as_ref()
                    .and_then(|params| params.get("protocolVersion"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
                    requested
                } else {
                    LATEST_PROTOCOL_VERSION
                };
                ready(Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": true }, "prompts": { "listChanged": false } },
                    "serverInfo": { "name": self.options.name, "version": self.options.version },
                    "instructions": catalog.instructions,
                })))
            }
            "ping" => ready(Ok(json!({}))),
            "tools/list" => ready(
                check_list(params.as_ref()).map(|()| {
                    let tools: Vec<Value> = catalog
                        .tools_for((self.options.dangerous)(), self.options.audience)
                        .map(|tool| tool.listed.clone())
                        .collect();
                    json!({ "tools": tools })
                }),
            ),
            "prompts/list" => ready(check_list(params.as_ref()).map(|()| {
                let prompts: Vec<Value> = catalog
                    .guides
                    .iter()
                    .map(|guide| json!({ "name": guide.name, "title": guide.title, "description": guide.description }))
                    .collect();
                json!({ "prompts": prompts })
            })),
            "prompts/get" => ready(check_prompt(params.as_ref()).and_then(|name| {
                match catalog.guides.iter().find(|guide| guide.name == name) {
                    Some(guide) => Ok(json!({
                        "description": guide.description,
                        "messages": [{ "role": "user", "content": { "type": "text", "text": guide.body } }],
                    })),
                    None => Err((
                        -32602,
                        format!("MCP error -32602: EO has no guide named \"{name}\"."),
                    )),
                }
            })),
            "tools/call" => {
                let (name, arguments) = match check_call(params.as_ref()) {
                    Ok(call) => call,
                    Err(error) => return ready(Err(error)),
                };
                // Asked now rather than at initialize (EO-585): a call is the agent's only while
                // the turn that holds the credential is.
                let acting = session
                    .owner
                    .as_deref()
                    .and_then(|owner| (self.options.acting_agent)(owner));
                let mut ask = Map::new();
                ask.insert("audience".into(), self.options.audience.name().into());
                ask.insert(
                    "client".into(),
                    session.client.clone().map_or(Value::Null, Value::String),
                );
                ask.insert("name".into(), name.into());
                if let Some(arguments) = arguments {
                    ask.insert("arguments".into(), arguments);
                }
                ask.insert(
                    "dangerousOperations".into(),
                    (self.options.dangerous)().into(),
                );
                ask.insert(
                    "actingAgentId".into(),
                    acting.map_or(Value::Null, Value::String),
                );
                ask.insert(
                    "pathsFrom".into(),
                    (self.options.paths_from)(session.owner.as_deref()),
                );
                let ran = (self.options.run)(Value::Object(ask));
                Box::pin(async move {
                    respond(&id, ran.await.map_err(|error| (-32603, error)))
                })
            }
            _ => ready(Err((-32601, "Method not found".to_owned()))),
        }
    }
}

/// `{result, jsonrpc, id}`, or `{jsonrpc, id, error}`.
fn respond(id: &Value, outcome: Result<Value, (i64, String)>) -> Value {
    match outcome {
        Ok(result) => json!({ "result": result, "jsonrpc": "2.0", "id": id }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    }
}

/// The name zod gives what it received.
fn received(value: Option<&Value>) -> &'static str {
    crate::ported::received(value)
}

/// One `invalid_type` issue, as zod writes it into a thrown error's message.
fn issue(expected: &str, path: &[&str], got: Option<&Value>) -> Value {
    json!({
        "expected": expected,
        "code": "invalid_type",
        "path": path,
        "message": format!("Invalid input: expected {expected}, received {}", received(got)),
    })
}

/// A `ZodError`'s message (`JSON.stringify(issues, null, 2)`), as the protocol answers a request
/// its schema refused: `InternalError`, since the error carries no code of its own.
fn zod_error(issues: Vec<Value>) -> (i64, String) {
    let mut text = Vec::new();
    let mut writer = serde_json::Serializer::with_formatter(
        &mut text,
        serde_json::ser::PrettyFormatter::with_indent(b"  "),
    );
    let _ = serde::Serialize::serialize(&Value::Array(issues), &mut writer);
    (-32603, String::from_utf8_lossy(&text).into_owned())
}

fn is_record(value: &Value) -> bool {
    value.is_object()
}

/// `ListToolsRequestSchema` / `ListPromptsRequestSchema`: params optional, `cursor` a string.
fn check_list(params: Option<&Value>) -> Result<(), (i64, String)> {
    match params {
        None => Ok(()),
        Some(Value::Object(fields)) => match fields.get("cursor") {
            None | Some(Value::String(_)) => Ok(()),
            other => Err(zod_error(vec![issue(
                "string",
                &["params", "cursor"],
                other,
            )])),
        },
        other => Err(zod_error(vec![issue("object", &["params"], other)])),
    }
}

/// `GetPromptRequestSchema`: the guide's name, or the issues.
fn check_prompt(params: Option<&Value>) -> Result<String, (i64, String)> {
    match params {
        Some(Value::Object(fields)) => match fields.get("name") {
            Some(Value::String(name)) => Ok(name.clone()),
            other => Err(zod_error(vec![issue("string", &["params", "name"], other)])),
        },
        other => Err(zod_error(vec![issue("object", &["params"], other)])),
    }
}

/// `CallToolRequestSchema`: the tool's name and its arguments, or the issues.
fn check_call(params: Option<&Value>) -> Result<(String, Option<Value>), (i64, String)> {
    let Some(Value::Object(fields)) = params else {
        return Err(zod_error(vec![issue("object", &["params"], params)]));
    };
    let mut issues = Vec::new();
    let name = match fields.get("name") {
        Some(Value::String(name)) => Some(name.clone()),
        other => {
            issues.push(issue("string", &["params", "name"], other));
            None
        }
    };
    let arguments = match fields.get("arguments") {
        None => None,
        Some(value) if is_record(value) => Some(value.clone()),
        other => {
            issues.push(issue("record", &["params", "arguments"], other));
            None
        }
    };
    match name {
        Some(name) if issues.is_empty() => Ok((name, arguments)),
        _ => Err(zod_error(issues)),
    }
}

/// What the client called itself at initialize (`clientNameFrom`).
fn client_name(body: Option<&Value>) -> Option<String> {
    let name = body?
        .get("params")?
        .get("clientInfo")?
        .get("name")?
        .as_str()?;
    (!crate::ported::js_trim(name).is_empty()).then(|| name.to_owned())
}

/// `isJsonContentType`: the media type's essence is `application/json`.
fn is_json_content_type(header: Option<&str>) -> bool {
    let Some(header) = header else { return false };
    if header == "application/json" {
        return true;
    }
    let essence = header
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    essence == "application/json"
}

fn is_request_id(value: &Value) -> bool {
    value.is_string() || value.as_i64().is_some() || value.as_u64().is_some()
}

/// `JSONRPCRequestSchema` (strict).
fn is_jsonrpc_request(value: &Value) -> bool {
    let Some(fields) = value.as_object() else {
        return false;
    };
    fields.get("jsonrpc") == Some(&json!("2.0"))
        && fields.get("id").is_some_and(is_request_id)
        && fields.get("method").is_some_and(Value::is_string)
        && fields.get("params").is_none_or(Value::is_object)
        && fields
            .keys()
            .all(|key| matches!(key.as_str(), "jsonrpc" | "id" | "method" | "params"))
}

/// `JSONRPCMessageSchema`: a request, a notification, a result or an error.
fn is_jsonrpc_message(value: &Value) -> bool {
    let Some(fields) = value.as_object() else {
        return false;
    };
    if fields.get("jsonrpc") != Some(&json!("2.0")) {
        return false;
    }
    let only = |allowed: &[&str]| fields.keys().all(|key| allowed.contains(&key.as_str()));
    let notification = fields.get("method").is_some_and(Value::is_string)
        && fields.get("params").is_none_or(Value::is_object)
        && only(&["jsonrpc", "method", "params"]);
    let result = fields.get("id").is_some_and(is_request_id)
        && fields.get("result").is_some_and(Value::is_object)
        && only(&["jsonrpc", "id", "result"]);
    let error = fields.get("id").is_none_or(is_request_id)
        && fields.get("error").is_some_and(|error| {
            error
                .get("code")
                .is_some_and(|code| code.as_i64().is_some())
                && error.get("message").is_some_and(Value::is_string)
        })
        && only(&["jsonrpc", "id", "error"]);
    is_jsonrpc_request(value) || notification || result || error
}

/// `isInitializeRequest`: `initialize`, with a protocol version, capabilities and a client that
/// says its name and version.
pub fn is_initialize_request(value: &Value) -> bool {
    if value.get("method").and_then(Value::as_str) != Some("initialize") {
        return false;
    }
    let Some(params) = value.get("params").and_then(Value::as_object) else {
        return false;
    };
    params.get("protocolVersion").is_some_and(Value::is_string)
        && params.get("capabilities").is_some_and(Value::is_object)
        && params.get("clientInfo").is_some_and(|info| {
            info.get("name").is_some_and(Value::is_string)
                && info.get("version").is_some_and(Value::is_string)
        })
}
