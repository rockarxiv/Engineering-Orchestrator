//! The socket (`mcpHost/http.ts`'s `startListener` and Node's `http` server under it): HTTP/1.1
//! on 127.0.0.1, one task per connection on the core's actor, keep-alive between requests.
//!
//! What Node's server does that a client can tell apart is done here the same way: the request
//! line and headers read within ten seconds and the whole request within thirty
//! (`headersTimeout`, `requestTimeout`), at most sixty-four connections at once
//! (`maxConnections`, the rest closed as they arrive), `Expect: 100-continue` answered before the
//! body is read, bodies sent with `Content-Length` or chunked, and a response whose body is a
//! stream (the protocol's server-sent events) written chunked until its sender is dropped or the
//! client goes away. Closing the listener stops accepting at once and gives open connections two
//! seconds before they are cut (`closeListener`), on the core's timers as Node's `setTimeout` is
//! on its.
//!
//! The checks `startListener`'s `handle` makes before a request reaches the protocol, and their
//! words, are [`super::session`]'s; this file only carries bytes.

use std::cell::Cell;
use std::net::SocketAddr;
use std::rc::Rc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc};

use crate::core::timers::Timers;

/// `server.maxConnections`.
const MAX_CONNECTIONS: usize = 64;
/// `server.headersTimeout`.
const HEADERS_TIMEOUT: Duration = Duration::from_secs(10);
/// `server.requestTimeout`.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Node's `keepAliveTimeout`: how long an idle connection is kept for its next request.
const KEEP_ALIVE: Duration = Duration::from_secs(5);
/// How long a closing listener waits for open connections (`closeListener`).
const FORCED_CLOSE_MS: u64 = 2000;
/// A head longer than this is not a request (Node's `maxHeaderSize`, 16 KiB).
const MAX_HEAD_BYTES: usize = 16 * 1024;

/// One request, as the protocol reads it.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// The request target, query included (`req.url`).
    pub url: String,
    /// Names lower-cased; a repeated header joined with `, ` as Node joins it, except `host`,
    /// `authorization`, `content-type` and the other single-valued ones, where the first wins.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// More than the protocol will read was sent (`MAX_BODY_BYTES` is the protocol's).
    pub body_over: bool,
    pub remote: Option<SocketAddr>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What a response's body is.
pub enum Body {
    Empty,
    Text(String),
    /// Server-sent events: each string written as it arrives, until the sender is dropped.
    Stream(mpsc::UnboundedReceiver<String>),
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

impl Response {
    pub fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Body::Empty,
        }
    }

    pub fn json(status: u16, text: String, extra: &[(&str, &str)]) -> Self {
        let mut headers = vec![("Content-Type".to_owned(), "application/json".to_owned())];
        headers.extend(
            extra
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
        );
        Self {
            status,
            headers,
            body: Body::Text(text),
        }
    }
}

/// What answers a request: the protocol host.
pub type Handle =
    Rc<dyn Fn(Request) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response>>>>;

/// Single-valued headers Node keeps the first of rather than joining.
const FIRST_WINS: [&str; 16] = [
    "age",
    "authorization",
    "content-length",
    "content-type",
    "etag",
    "expires",
    "from",
    "host",
    "if-modified-since",
    "if-unmodified-since",
    "last-modified",
    "location",
    "max-forwards",
    "proxy-authorization",
    "referer",
    "user-agent",
];

/// A bound listener, serving until [`Listener::close`].
pub struct Listener {
    pub port: u16,
    state: Rc<State>,
}

struct State {
    closing: Cell<bool>,
    /// Wakes the accept loop and every idle connection when the listener closes.
    closed: Notify,
    /// Cuts every connection, as `closeAllConnections` does.
    cut: Notify,
    open: Cell<usize>,
    /// Woken whenever a connection ends, for [`Listener::close`] to see when none are left.
    ended: Notify,
    /// Whether the accept loop has let the socket go, and its wake-up when it does.
    released: Cell<bool>,
    let_go: Notify,
}

/// Binds `127.0.0.1:port` (0: the OS picks). The error is Node's `error.code`'s spelling where
/// it is the one a person can act on: `EADDRINUSE`.
pub async fn bind(port: u16) -> Result<TcpListener, BindError> {
    TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AddrInUse {
                BindError::InUse
            } else {
                BindError::Other(error.to_string())
            }
        })
}

#[derive(Debug)]
pub enum BindError {
    InUse,
    Other(String),
}

/// `freePort()`: a port nothing is using, released again before it is returned.
pub async fn free_port() -> Option<u16> {
    let probe = TcpListener::bind(("127.0.0.1", 0)).await.ok()?;
    probe.local_addr().ok().map(|address| address.port())
}

/// Serves `listener` with `handle`, on the actor (`spawn_local`).
pub fn serve(listener: TcpListener, handle: Handle) -> Listener {
    let port = listener
        .local_addr()
        .map(|address| address.port())
        .unwrap_or(0);
    let state = Rc::new(State {
        closing: Cell::new(false),
        closed: Notify::new(),
        cut: Notify::new(),
        open: Cell::new(0),
        ended: Notify::new(),
        released: Cell::new(false),
        let_go: Notify::new(),
    });
    let accepting = Rc::clone(&state);
    tokio::task::spawn_local(async move {
        loop {
            let accepted = tokio::select! {
                accepted = listener.accept() => accepted,
                () = accepting.closed.notified() => break,
            };
            if accepting.closing.get() {
                break;
            }
            let Ok((stream, remote)) = accepted else {
                continue;
            };
            if accepting.open.get() >= MAX_CONNECTIONS {
                drop(stream);
                continue;
            }
            accepting.open.set(accepting.open.get() + 1);
            let connection = Rc::clone(&accepting);
            let handle = Rc::clone(&handle);
            tokio::task::spawn_local(async move {
                let _ = stream.set_nodelay(true);
                tokio::select! {
                    () = serve_connection(stream, remote, handle, &connection) => {}
                    () = connection.cut.notified() => {}
                }
                connection.open.set(connection.open.get().saturating_sub(1));
                connection.ended.notify_waiters();
            });
        }
        drop(listener);
        accepting.released.set(true);
        accepting.let_go.notify_waiters();
    });
    Listener { port, state }
}

impl Listener {
    /// Stops accepting at once; open connections end on their own within two seconds or are cut
    /// (`closeListener`). Idle keep-alive connections end now, as Node's `close` ends them.
    pub async fn close(&self, timers: &dyn Timers) {
        let released = self.state.let_go.notified();
        tokio::pin!(released);
        released.as_mut().enable();
        self.state.closing.set(true);
        self.state.closed.notify_waiters();
        // The port is free once this resolves, so it can be bound again at once (a restart).
        if !self.state.released.get() {
            released.await;
        }
        if self.state.open.get() == 0 {
            return;
        }
        let forced = timers.sleep(FORCED_CLOSE_MS);
        tokio::pin!(forced);
        loop {
            if self.state.open.get() == 0 {
                return;
            }
            let ended = self.state.ended.notified();
            tokio::select! {
                () = ended => {}
                () = &mut forced => {
                    self.state.cut.notify_waiters();
                    return;
                }
            }
        }
    }
}

/// What reading a request ended in.
enum Read {
    Request(Request, bool),
    /// The client closed, or sent nothing in time: the connection ends quietly.
    Gone,
    /// Node answers these itself, without the handler.
    Refuse(u16),
}

async fn serve_connection(
    mut stream: TcpStream,
    remote: SocketAddr,
    handle: Handle,
    state: &State,
) {
    let mut buffer: Vec<u8> = Vec::new();
    let mut first = true;
    loop {
        let read = {
            let idle = if first { REQUEST_TIMEOUT } else { KEEP_ALIVE };
            tokio::select! {
                read = read_request(&mut stream, &mut buffer, remote, idle) => read,
                () = state.closed.notified(), if buffer.is_empty() => Read::Gone,
            }
        };
        first = false;
        let (request, keep_alive) = match read {
            Read::Request(request, keep_alive) => (request, keep_alive),
            Read::Gone => return,
            Read::Refuse(status) => {
                let _ = write_head(&mut stream, status, &[], Some(0), false).await;
                return;
            }
        };
        let response = handle(request).await;
        let keep_alive = keep_alive && !state.closing.get();
        if !write_response(&mut stream, response, keep_alive).await || !keep_alive {
            let _ = stream.shutdown().await;
            return;
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

async fn write_head(
    stream: &mut TcpStream,
    status: u16,
    headers: &[(String, String)],
    length: Option<usize>,
    keep_alive: bool,
) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    match length {
        Some(length) => head.push_str(&format!("Content-Length: {length}\r\n")),
        None => head.push_str("Transfer-Encoding: chunked\r\n"),
    }
    if keep_alive {
        head.push_str("Connection: keep-alive\r\nKeep-Alive: timeout=5\r\n\r\n");
    } else {
        head.push_str("Connection: close\r\n\r\n");
    }
    stream.write_all(head.as_bytes()).await
}

/// Writes `response`; false when the client has gone.
async fn write_response(stream: &mut TcpStream, response: Response, keep_alive: bool) -> bool {
    match response.body {
        Body::Empty => write_head(
            stream,
            response.status,
            &response.headers,
            Some(0),
            keep_alive,
        )
        .await
        .is_ok(),
        Body::Text(text) => {
            write_head(
                stream,
                response.status,
                &response.headers,
                Some(text.len()),
                keep_alive,
            )
            .await
            .is_ok()
                && stream.write_all(text.as_bytes()).await.is_ok()
        }
        Body::Stream(mut events) => {
            // `Connection: keep-alive` is the protocol's own header on a stream; not repeated.
            let headers: Vec<(String, String)> = response
                .headers
                .into_iter()
                .filter(|(name, _)| !name.eq_ignore_ascii_case("connection"))
                .collect();
            if write_head(stream, response.status, &headers, None, keep_alive)
                .await
                .is_err()
            {
                return false;
            }
            let (mut reader, mut writer) = stream.split();
            let mut probe = [0_u8; 512];
            loop {
                tokio::select! {
                    event = events.recv() => match event {
                        Some(event) => {
                            let chunk = format!("{:x}\r\n{event}\r\n", event.len());
                            if writer.write_all(chunk.as_bytes()).await.is_err() {
                                return false;
                            }
                        }
                        None => break,
                    },
                    // The client going away while nothing is being written: what Node hears as the
                    // stream's `cancel`. The receiver is dropped with this task, which the
                    // protocol host reads as the stream being gone.
                    read = reader.read(&mut probe) => match read {
                        Ok(0) | Err(_) => return false,
                        Ok(_) => {}
                    },
                }
            }
            writer.write_all(b"0\r\n\r\n").await.is_ok()
        }
    }
}

/// Reads one request: its head, then its body by `Content-Length` or chunks.
async fn read_request(
    stream: &mut TcpStream,
    buffer: &mut Vec<u8>,
    remote: SocketAddr,
    idle: Duration,
) -> Read {
    let started = tokio::time::Instant::now();
    // The head.
    let head_end = loop {
        if let Some(end) = find(buffer, b"\r\n\r\n") {
            break end;
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Read::Refuse(431);
        }
        // Nothing yet: the keep-alive (or first request) wait; then the headers' own limit.
        let limit = if buffer.is_empty() {
            idle
        } else {
            HEADERS_TIMEOUT.saturating_sub(started.elapsed())
        };
        match read_more(stream, buffer, limit).await {
            Some(true) => {}
            Some(false) => return Read::Gone,
            None if buffer.is_empty() => return Read::Gone,
            None => return Read::Refuse(408),
        }
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    buffer.drain(..head_end + 4);
    let mut lines = head.split("\r\n");
    let Some(request_line) = lines.next() else {
        return Read::Refuse(400);
    };
    let mut parts = request_line.split(' ');
    let (Some(method), Some(url), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return Read::Refuse(400);
    };
    if !version.starts_with("HTTP/1.") {
        return Read::Refuse(400);
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Read::Refuse(400);
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_owned();
        match headers.iter_mut().find(|(key, _)| *key == name) {
            Some(_) if FIRST_WINS.contains(&name.as_str()) => {}
            Some((_, existing)) => {
                existing.push_str(", ");
                existing.push_str(&value);
            }
            None => headers.push((name, value)),
        }
    }
    let get = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let keep_alive = match get("connection") {
        Some(connection) => !connection.to_ascii_lowercase().contains("close"),
        None => version == "HTTP/1.1",
    };
    if get("expect").is_some_and(|expect| expect.eq_ignore_ascii_case("100-continue"))
        && stream
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .await
            .is_err()
    {
        return Read::Gone;
    }

    let deadline = REQUEST_TIMEOUT;
    let mut body = Vec::new();
    let mut over = false;
    let chunked = get("transfer-encoding")
        .is_some_and(|coding| coding.to_ascii_lowercase().contains("chunked"));
    if chunked {
        loop {
            let line_end = loop {
                if let Some(end) = find(buffer, b"\r\n") {
                    break end;
                }
                match read_more(stream, buffer, deadline.saturating_sub(started.elapsed())).await {
                    Some(true) => {}
                    Some(false) => return Read::Gone,
                    None => return Read::Refuse(408),
                }
            };
            let size_text = String::from_utf8_lossy(&buffer[..line_end]).into_owned();
            let size_text = size_text.split(';').next().unwrap_or("").trim().to_owned();
            let Ok(size) = usize::from_str_radix(&size_text, 16) else {
                return Read::Refuse(400);
            };
            buffer.drain(..line_end + 2);
            if size == 0 {
                // Trailers, up to the blank line.
                loop {
                    if let Some(end) = find(buffer, b"\r\n") {
                        let blank = end == 0;
                        buffer.drain(..end + 2);
                        if blank {
                            break;
                        }
                        continue;
                    }
                    match read_more(stream, buffer, deadline.saturating_sub(started.elapsed()))
                        .await
                    {
                        Some(true) => {}
                        Some(false) => return Read::Gone,
                        None => return Read::Refuse(408),
                    }
                }
                break;
            }
            while buffer.len() < size + 2 {
                match read_more(stream, buffer, deadline.saturating_sub(started.elapsed())).await {
                    Some(true) => {}
                    Some(false) => return Read::Gone,
                    None => return Read::Refuse(408),
                }
            }
            take(&mut body, &mut over, &buffer[..size]);
            buffer.drain(..size + 2);
        }
    } else if let Some(length) = get("content-length") {
        let Ok(length) = length.parse::<usize>() else {
            return Read::Refuse(400);
        };
        let mut left = length;
        while left > 0 {
            if buffer.is_empty() {
                match read_more(stream, buffer, deadline.saturating_sub(started.elapsed())).await {
                    Some(true) => {}
                    Some(false) => return Read::Gone,
                    None => return Read::Refuse(408),
                }
            }
            let now = left.min(buffer.len());
            take(&mut body, &mut over, &buffer[..now]);
            buffer.drain(..now);
            left -= now;
        }
    }
    Read::Request(
        Request {
            method: method.to_owned(),
            url: url.to_owned(),
            headers,
            body,
            body_over: over,
            remote: Some(remote),
        },
        keep_alive,
    )
}

/// The protocol's ceiling on a body (`MAX_BODY_BYTES`): what is past it is counted, not kept.
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

fn take(body: &mut Vec<u8>, over: &mut bool, bytes: &[u8]) {
    if *over || body.len() + bytes.len() > MAX_BODY_BYTES {
        *over = true;
        body.clear();
        return;
    }
    body.extend_from_slice(bytes);
}

/// More bytes into `buffer`: `Some(true)` read some, `Some(false)` the client closed, `None`
/// nothing came within `limit`.
async fn read_more(stream: &mut TcpStream, buffer: &mut Vec<u8>, limit: Duration) -> Option<bool> {
    let mut chunk = [0_u8; 16 * 1024];
    match tokio::time::timeout(limit, stream.read(&mut chunk)).await {
        Err(_) => None,
        Ok(Ok(0) | Err(_)) => Some(false),
        Ok(Ok(read)) => {
            buffer.extend_from_slice(&chunk[..read]);
            Some(true)
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Whether the far end is this machine (`isLoopback`).
pub fn is_loopback(remote: Option<SocketAddr>) -> bool {
    match remote {
        Some(SocketAddr::V4(address)) => address.ip().octets() == [127, 0, 0, 1],
        Some(SocketAddr::V6(address)) => {
            let ip = address.ip();
            ip.is_loopback()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.octets() == [127, 0, 0, 1])
        }
        None => false,
    }
}
