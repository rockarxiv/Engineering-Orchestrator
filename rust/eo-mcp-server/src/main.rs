//! EO's provider-neutral MCP service, ported from `apps/desktop/src/main/mcp/eoServer.mjs`.
//!
//! Both Claude and Codex launch it over stdio with the same environment (invariant 12), so it is
//! held to the original byte for byte: the same newline-delimited JSON-RPC, the same tool list,
//! the same answers and refusals, the same reads of the EO database — opened read-only — and the
//! same requests to the main process for every write. `eoServerRust.test.ts` drives both with the
//! same messages and requires the same output and the same requests.

mod bridge;
mod db;
mod json;
mod jsstr;
mod regex;
mod render;
mod search;
mod service;

use json::{Json, Thrown};
use jsstr::JsStr;
use service::{Environment, Handled, Service};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

/// Deep enough for any message a parser without recursion can hand the serializer.
const HANDLER_STACK_BYTES: usize = 256 * 1024 * 1024;

/// `{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}`.
fn parse_error() -> Json {
    crate::obj![
        ("jsonrpc", Json::str("2.0")),
        ("id", Json::Null),
        (
            "error",
            crate::obj![
                ("code", Json::Num(-32700.0)),
                ("message", Json::str("Parse error"))
            ]
        )
    ]
}

/// `process.stdout.write(`${JSON.stringify(response)}\n`)`, with what the stringify throws
/// answered as a parse error, as the original's `catch` answers it.
fn write_response(out: &Mutex<std::io::Stdout>, response: &Json) {
    let line = json::stringify(response)
        .or_else(|_| json::stringify(&parse_error()))
        .unwrap_or_default();
    let mut bytes = json::to_utf8(&line);
    bytes.push(b'\n');
    if let Ok(stdout) = out.lock() {
        let mut stdout = stdout.lock();
        let _ = stdout.write_all(&bytes);
        let _ = stdout.flush();
    }
}

fn respond_later(id: Option<Json>, result: Result<Json, Thrown>) -> Json {
    match result {
        Ok(result) => {
            let mut response = json::Obj::new();
            response.insert("jsonrpc", Json::str("2.0"));
            if let Some(id) = id {
                response.insert("id", id);
            }
            response.insert("result", result);
            Json::Obj(response)
        }
        Err(_) => parse_error(),
    }
}

/// `serveStdio`: one JSON-RPC message per line, read until stdin closes; each answered as it is
/// done, a write or a search on its own thread as the original awaits them.
fn serve() {
    let service = Service::new(Environment::from_process());
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let mut pending = Vec::new();
    let mut input = std::io::stdin().lock();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match input.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        // A line the stream ended in the middle of is never answered, as in the original.
        if buffer.last() != Some(&b'\n') {
            break;
        }
        buffer.pop();
        let line = JsStr::from(String::from_utf8_lossy(&buffer).as_ref()).trim();
        if line.is_empty() {
            continue;
        }
        let handled = json::parse(&line).and_then(|request| service.handle(&request));
        match handled {
            Err(_) => write_response(&out, &parse_error()),
            Ok(Handled::Nothing) => {}
            Ok(Handled::Respond(response)) => write_response(&out, &response),
            Ok(Handled::Later(id, work)) => {
                let shared = Arc::clone(&out);
                let out = Arc::clone(&out);
                let spawned = std::thread::Builder::new()
                    .stack_size(HANDLER_STACK_BYTES)
                    .spawn(move || write_response(&out, &respond_later(id, work())));
                match spawned {
                    Ok(handle) => pending.push(handle),
                    Err(_) => write_response(&Arc::clone(&shared), &parse_error()),
                }
            }
        }
    }
    // The original's process lives until what it awaits has answered.
    for handle in pending {
        let _ = handle.join();
    }
}

fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == search::SEARCH_WORKER_ARG)
    {
        std::process::exit(search::run_worker());
    }
    // The handler runs on a thread with room to serialize anything the parser accepted.
    match std::thread::Builder::new()
        .stack_size(HANDLER_STACK_BYTES)
        .spawn(serve)
    {
        Ok(handle) => {
            let _ = handle.join();
        }
        Err(_) => serve(),
    }
}
