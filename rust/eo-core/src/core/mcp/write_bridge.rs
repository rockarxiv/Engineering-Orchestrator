//! The agent write bridge (`mcp/writeBridge.ts`, EO-543), on the core's HTTP listener
//! ([`super::http`]): where the `eo` server hands every write an agent asks for.
//!
//! The `eo` server is a child process with a read-only database and no other way back into EO, so
//! `comment`, `attachment_add`, `memory_note`, `repository_checkout`, `skill_read`, the learning
//! review's skill tools and the module-change tools ask here, and the tool answers with what the
//! core wrote — never "written" of something that was not.
//!
//! **One credential per item, minted from a secret this process holds and never writes down**
//! (HMAC-SHA-256 over the item, hex): `<item>.<mac>`, or `<item>~<tool>,<tool>.<mac>` for a
//! credential minted for some writes alone (EO-717), the list under the MAC so a turn cannot widen
//! it. A credential from a process that has stopped opens nothing, because the secret went with it.
//! Loopback only, on a port the system chooses, bound the first time an address is asked for.
//!
//! What a request is answered with, and in what order it is refused (unknown path, credential,
//! size, JSON, tool, the credential's writes), is `writeBridge.ts`'s, word for word; what the
//! handler answers is the supervisor's (`supervisor::agent_writes`).

use std::cell::RefCell;
use std::rc::Rc;

use hmac::{Hmac, Mac};
use rand::RngCore;
use serde_json::{Map, Value, json};

use super::http::{self, Listener, Request, Response};
use crate::core::timers::Timers;

/// Where the bridge answers.
pub const PATH: &str = "/agent-write";
/// `MAX_BODY_BYTES`: generous for a note or a comment, far short of holding this process's memory.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Between a credential's item and the writes it was minted for: in neither a UUID nor a tool name.
pub const WRITES_SEPARATOR: char = '~';

/// `SKILL_WRITE_TOOLS`.
pub const SKILL_WRITE_TOOLS: [&str; 5] = [
    "skill_view",
    "skill_create",
    "skill_patch",
    "skill_file_write",
    "skill_file_remove",
];

/// `AGENT_WRITE_TOOLS`: the `eo` server's tools that write, or act, through the bridge.
pub const AGENT_WRITE_TOOLS: [&str; 13] = [
    "comment",
    "attachment_add",
    "memory_note",
    "repository_checkout",
    "skill_read",
    "skill_view",
    "skill_create",
    "skill_patch",
    "skill_file_write",
    "skill_file_remove",
    "module_change_prepare",
    "module_change_edit",
    "module_change_freeze",
];

/// `skillToolNotServed(tool)` (EO-732).
pub fn skill_tool_not_served(tool: &str) -> String {
    format!(
        "Only a learning review may write skills, so EO serves {tool} to no other turn, and nothing was read or written."
    )
}

/// `{ ok: false, code, problem }`.
pub fn refused(code: &str, problem: impl Into<String>) -> Value {
    json!({ "ok": false, "code": code, "problem": problem.into() })
}

/// The secret a process's credentials are minted from (`randomBytes(32)`).
#[derive(Clone)]
pub struct Secret([u8; 32]);

/// What a bearer this process minted is for: the item, and the writes it was minted for where it
/// names some.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub item_id: String,
    pub writes: Option<Vec<String>>,
}

impl Secret {
    /// A fresh secret, never written down.
    pub fn random() -> Self {
        let mut bytes = [0_u8; 32];
        rand::thread_rng().fill_bytes(&mut bytes);
        Self(bytes)
    }

    /// A given secret (a replay's).
    pub fn of(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// `mac(subject)`: HMAC-SHA-256, as lower-case hex.
    pub fn mac(&self, subject: &str) -> String {
        let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(&self.0)
            .expect("HMAC takes a key of any length");
        mac.update(subject.as_bytes());
        mac.finalize()
            .into_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// `tokenFor(itemId, writes?)`: the address a turn on this item hands its writes to.
    pub fn token_for(&self, url: &str, item_id: &str, writes: Option<&[String]>) -> Value {
        match writes {
            None => json!({ "url": url, "token": format!("{item_id}.{}", self.mac(item_id)) }),
            Some(writes) => {
                let subject = format!("{item_id}{WRITES_SEPARATOR}{}", writes.join(","));
                json!({ "url": url, "token": format!("{subject}.{}", self.mac(&subject)), "writes": writes })
            }
        }
    }

    /// `grantOf(header)`: what a bearer is for, or `None` where it is not one this secret minted.
    pub fn grant_of(&self, header: Option<&str>) -> Option<Grant> {
        let bearer = crate::ported::js_trim(header?.strip_prefix("Bearer ")?);
        let dot = bearer.rfind('.')?;
        if dot == 0 {
            return None;
        }
        let subject = &bearer[..dot];
        let given = &bearer.as_bytes()[dot + 1..];
        let expected = self.mac(subject);
        let expected = expected.as_bytes();
        if given.len() != expected.len()
            || given
                .iter()
                .zip(expected)
                .fold(0_u8, |unequal, (a, b)| unequal | (a ^ b))
                != 0
        {
            return None;
        }
        match subject.find(WRITES_SEPARATOR) {
            None => Some(Grant {
                item_id: subject.to_owned(),
                writes: None,
            }),
            Some(tilde) => Some(Grant {
                item_id: subject[..tilde].to_owned(),
                writes: Some(
                    subject[tilde + 1..]
                        .split(',')
                        .filter(|tool| AGENT_WRITE_TOOLS.contains(tool))
                        .map(str::to_owned)
                        .collect(),
                ),
            }),
        }
    }
}

/// A future on the core's single thread.
pub type LocalFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T>>>;

/// The main process's half (`AgentWriteHandler`): apply the rules for this tool and write, for
/// the turn it is driving on this item. `Err` is what the TypeScript's handler threw.
pub trait AgentWriteHandler {
    fn handle(
        &self,
        item_id: String,
        request: Value,
        writes: Option<Vec<String>>,
    ) -> LocalFuture<Result<Value, String>>;
}

/// `AgentWriteRequestSchema.safeParse(parsed)`: `{ tool, args }`, or `None`. Zod 4 holds
/// `args: z.unknown()` to being there, so a request without it is not one.
pub fn write_request(parsed: &Value) -> Option<Value> {
    let fields = parsed.as_object()?;
    let tool = fields.get("tool")?.as_str()?;
    if !AGENT_WRITE_TOOLS.contains(&tool) {
        return None;
    }
    let mut request = Map::new();
    request.insert("tool".into(), json!(tool));
    request.insert("args".into(), fields.get("args")?.clone());
    Some(Value::Object(request))
}

/// `onRequest(request, response)`: the status and the body, the handler asked only where every
/// check before it passed.
pub async fn answer(
    secret: &Secret,
    handler: &dyn AgentWriteHandler,
    request: &Request,
) -> (u16, Value) {
    if request.method != "POST" || request.url != PATH {
        return (404, refused("NOT_FOUND", "EO has nothing here."));
    }
    let Some(grant) = secret.grant_of(request.header("authorization")) else {
        return (
            401,
            refused(
                "UNRECOGNISED_CREDENTIAL",
                "EO did not recognise this run's credential, so nothing was written.",
            ),
        );
    };
    if request.body_over || request.body.len() > MAX_BODY_BYTES {
        return (
            413,
            refused(
                "TOO_LARGE",
                "That request is far larger than anything an agent writes, so nothing was written.",
            ),
        );
    }
    let raw = String::from_utf8_lossy(&request.body);
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
        return (
            400,
            refused(
                "UNREADABLE",
                "EO could not read that request, so nothing was written.",
            ),
        );
    };
    let Some(write) = write_request(&parsed) else {
        return (
            400,
            refused(
                "UNREADABLE",
                "EO does not write anything for that tool, so nothing was written.",
            ),
        );
    };
    let tool = write["tool"].as_str().unwrap_or_default().to_owned();
    // A credential minted for some writes opens those alone (EO-717), whatever the server it was
    // handed to lists.
    if let Some(writes) = &grant.writes
        && !writes.contains(&tool)
    {
        let problem = if SKILL_WRITE_TOOLS.contains(&tool.as_str()) {
            skill_tool_not_served(&tool)
        } else {
            format!("This turn is not served {tool}, so nothing was written.")
        };
        return (403, refused("TOOL_NOT_SERVED", problem));
    }
    match handler.handle(grant.item_id, write, grant.writes).await {
        Ok(outcome) => (200, outcome),
        Err(message) => (
            200,
            refused("WRITE_FAILED", format!("EO could not write it: {message}")),
        ),
    }
}

/// The bridge: its secret, its handler, and its socket once bound.
pub struct WriteBridge {
    secret: Secret,
    handler: Rc<dyn AgentWriteHandler>,
    listening: RefCell<Option<(Listener, String)>>,
    /// Held while the socket is being bound, so a second caller waits for the first.
    starting: tokio::sync::Mutex<()>,
    /// Why it could not bind, said once.
    problem: RefCell<Option<String>>,
}

impl WriteBridge {
    pub fn new(secret: Secret, handler: Rc<dyn AgentWriteHandler>) -> Rc<Self> {
        Rc::new(Self {
            secret,
            handler,
            listening: RefCell::new(None),
            starting: tokio::sync::Mutex::new(()),
            problem: RefCell::new(None),
        })
    }

    /// The URL a write is posted to, binding the socket the first time: `None` where it cannot be
    /// bound (a turn with no bridge has write tools that answer nothing could be written).
    pub async fn url(self: &Rc<Self>) -> Option<String> {
        if let Some((_, url)) = self.listening.borrow().as_ref() {
            return Some(url.clone());
        }
        let _turn = self.starting.lock().await;
        if let Some((_, url)) = self.listening.borrow().as_ref() {
            return Some(url.clone());
        }
        if self.problem.borrow().is_some() {
            return None;
        }
        let socket = match http::bind(0).await {
            Ok(socket) => socket,
            Err(error) => {
                let problem = format!("{error:?}");
                eprintln!("[eo] EO's agent write bridge is not listening: {problem}");
                *self.problem.borrow_mut() = Some(problem);
                return None;
            }
        };
        let me = Rc::clone(self);
        let listener = http::serve(
            socket,
            Rc::new(move |request: Request| {
                let me = Rc::clone(&me);
                Box::pin(async move {
                    let (status, body) = answer(&me.secret, me.handler.as_ref(), &request).await;
                    Response::json(status, body.to_string(), &[])
                })
            }),
        );
        let url = format!("http://127.0.0.1:{}{PATH}", listener.port);
        *self.listening.borrow_mut() = Some((listener, url.clone()));
        Some(url)
    }

    /// `tokenFor(itemId, writes?)`, or `null` where the bridge is not listening.
    pub async fn token_for(self: &Rc<Self>, item_id: &str, writes: Option<&[String]>) -> Value {
        match self.url().await {
            Some(url) => self.secret.token_for(&url, item_id, writes),
            None => Value::Null,
        }
    }

    /// `close()`: no keep-alive socket an agent's process still holds is waited on past the
    /// listener's own grace.
    pub async fn close(&self, timers: &dyn Timers) {
        let listening = self.listening.borrow_mut().take();
        if let Some((listener, _)) = listening {
            listener.close(timers).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_credential_opens_what_it_was_minted_for_and_nothing_else() {
        let secret = Secret::of([7; 32]);
        let other = Secret::of([8; 32]);
        let plain = secret.token_for("u", "item-1", None);
        let token = plain["token"].as_str().unwrap_or_default();
        assert_eq!(
            secret.grant_of(Some(&format!("Bearer {token}"))),
            Some(Grant {
                item_id: "item-1".into(),
                writes: None
            })
        );
        assert_eq!(other.grant_of(Some(&format!("Bearer {token}"))), None);
        assert_eq!(secret.grant_of(Some(token)), None);
        let scoped = secret.token_for("u", "item-1", Some(&["memory_note".to_owned()]));
        let token = scoped["token"].as_str().unwrap_or_default();
        assert_eq!(scoped["writes"], json!(["memory_note"]));
        assert_eq!(
            secret
                .grant_of(Some(&format!("Bearer {token}")))
                .and_then(|grant| grant.writes),
            Some(vec!["memory_note".to_owned()])
        );
        let widened = token.replace("~memory_note.", "~memory_note,comment.");
        assert_eq!(secret.grant_of(Some(&format!("Bearer {widened}"))), None);
    }

    #[test]
    fn a_request_is_read_as_the_schema_reads_it() {
        assert_eq!(
            write_request(&json!({ "tool": "comment", "args": { "body": "x" }, "extra": 1 })),
            Some(json!({ "tool": "comment", "args": { "body": "x" } }))
        );
        assert_eq!(write_request(&json!({ "tool": "memory_note" })), None);
        assert_eq!(write_request(&json!({ "tool": "item_detail" })), None);
        assert_eq!(write_request(&json!(["comment"])), None);
    }
}
