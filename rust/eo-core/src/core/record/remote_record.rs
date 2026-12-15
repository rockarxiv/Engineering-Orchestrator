//! `record/remoteRecord.ts`: the record when it lives on somebody else's machine (EO-324), and
//! `managed/serverClient.ts`, the HTTP client it reaches that machine through, on reqwest.
//!
//! **Asking goes over the wire and does not queue.** `offerWork`, `renewClaims` and the leases are
//! questions only the record can answer, so a device that cannot reach its record is offered
//! nothing. **Telling is local first and queued always**: a move, a comment, a run event is the
//! local record's write ([`LocalRecord`]), and `outbound.ts`'s listeners (S12b) queue it for the
//! drain (`drain.rs`). What is remote about a remote record is the asking.
//!
//! Every request goes through [`RemoteRecord::ask`], which marks the link as it goes: a refusal
//! the record did answer counts as reached; only a transport that threw, or the client's own
//! "EO could not reach" sentence, marks this device offline.
//!
//! What this file calls that is not ported yet is asked through [`Unported`](crate::core::unported)
//! by the TypeScript function's name (`markOnline`, `markOffline`, `getAgent`,
//! `noticeOfferedAgentMissing`, the replica's writers, the messages' and skills' repositories, …):
//! [`ASKS`] lists each with the slice that answers it in a live run. Nothing here is installed:
//! the device record that builds one is S12b's.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::drain::mirror_record_comment;
use super::gated::{ipc, run_command, server_address};
use super::local_record::LocalRecord;
use crate::core::store::{Outcome, Thrown, comments, runs};
use crate::core::unported::{Deps, is_undefined};

/// A future on the core's single thread, borrowing what it runs on.
pub type LocalFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// The names this file asks through `Unported`, and who answers each in a live run.
pub const ASKS: &[(&str, &str)] = &[
    ("markOnline", "record/syncStatus.ts (S12b)"),
    ("markOffline", "record/syncStatus.ts (S12b)"),
    ("getAgent", "core::repo"),
    (
        "noticeOfferedAgentMissing",
        "record/stepAgentsHere.ts (S12b)",
    ),
    ("upsertReplicaItem", "db/repos/replicaRepo.ts (S12b)"),
    ("getItemType", "db/repos/itemTypesRepo.ts (S12b)"),
    ("upsertReplicaItemType", "db/repos/itemTypesRepo.ts (S12b)"),
    ("itemTypeViewOf", "ipc/itemTypeCommands.ts (S12b)"),
    ("upsertReplicaMessage", "core::repo"),
    ("forgetMessage", "core::repo"),
    ("openMessageOf", "messages/messages.ts (W8 C1)"),
    ("recordAssistBoard", "roles/assist.ts (S11)"),
    ("runSyncBookmark", "core::store (S12b names it)"),
    ("listRunEventsFrom", "db/repos/runEventsRepo.ts (S12b)"),
    ("markRunSynced", "core::store (S12b names it)"),
    ("memoryScopeProjectId", "db/repos/memoriesRepo.ts (S10a)"),
    ("supersedeProblem", "db/repos/memoriesRepo.ts (S10a)"),
    ("copyRecordMemories", "record/memoryReplica.ts (S12b)"),
    (
        "listConsolidations",
        "db/repos/consolidationsRepo.ts (S10a)",
    ),
    ("skillVersionOf", "core::repo (S10d)"),
    ("upsertReplicaSkill", "core::repo (S10d)"),
    ("holdSkillCopy", "core::repo (S10d)"),
    ("getSkill", "core::repo (S10d)"),
    ("transaction", "core::repo"),
    ("transaction.end", "core::repo"),
];

/// What the record's door answers for a channel it does not serve (`server/http.ts`): a record
/// older than `record:handleMessageFor`.
const NO_DELEGATED_CHANNEL: &str = "EO has no channel called \"record:handleMessageFor\".";

/// How many transcript lines one request carries when a run is sent ahead of its note.
const RUN_PAGE: i64 = 500;

/// `DEFAULT_TIMEOUT_MS`: how long the client waits for an answer.
pub const DEFAULT_TIMEOUT_MS: u64 = 15_000;

// ── Values as the TypeScript reads them ─────────────────────────────

/// `value[key]`, `undefined` as `None`.
pub(crate) fn field<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    value.get(key).filter(|found| !is_undefined(found))
}

/// `value[key]` where `null` and `undefined` are both nothing.
pub(crate) fn present<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    field(value, key).filter(|found| !found.is_null())
}

/// `value[key]`, as JSON holds it: `undefined` is eo-js's marker.
pub(crate) fn get(value: &Value, key: &str) -> Value {
    field(value, key)
        .cloned()
        .unwrap_or_else(eo_js::undefined_value)
}

/// `value[key] ?? null`.
pub(crate) fn or_null(value: &Value, key: &str) -> Value {
    present(value, key).cloned().unwrap_or(Value::Null)
}

/// JavaScript's truthiness.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Object(_) => !is_undefined(value),
        Value::Array(_) => true,
    }
}

/// `${value}`: a template literal's string.
pub(crate) fn js_text(value: &Value) -> String {
    eo_js::Js::of(value).to_js_string()
}

/// `encodeURIComponent(text)`.
fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `value[key]` in a template literal.
pub(crate) fn text_of(value: &Value, key: &str) -> String {
    js_text(&get(value, key))
}

/// A number as JavaScript reads one, `NaN` for what is not.
pub(crate) fn num(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}

/// A JSON array's entries; nothing for what is not one.
pub(crate) fn entries(value: Option<&Value>) -> Vec<Value> {
    value.and_then(Value::as_array).cloned().unwrap_or_default()
}

/// An object, copied with `fields` set as a spread after it sets them: a key already there keeps
/// its place.
pub(crate) fn spread(base: &Value, fields: &[(&str, Value)]) -> Value {
    let mut out = base.as_object().cloned().unwrap_or_default();
    for (key, value) in fields {
        out.insert((*key).to_owned(), value.clone());
    }
    Value::Object(out)
}

/// `asRunCommand(run, runCommandId(run.id, run.status), 0)`.
pub(crate) fn run_command_of(run: &Value) -> Outcome<Value> {
    let id = run_command::run_command_id(get(run, "id"), text_of(run, "status")).map_err(Thrown)?;
    run_command::as_run_command(run.clone(), id, 0.0).map_err(Thrown)
}

// ── The transport ────────────────────────────────────────────────────

/// `RecordTransport`: how a device reaches its record — the record half of the IPC contract, as a
/// function. Answers the contract's envelope (`{ ok: true, data }` or `{ ok: false, error }`), or
/// what the transport threw.
pub trait RecordTransport {
    fn request<'a>(
        &'a self,
        channel: &'a str,
        payload: Value,
    ) -> LocalFuture<'a, Result<Value, String>>;
}

/// `ServerClientOptions`.
pub struct ServerClientOptions {
    /// The server, as the person typed it. Normalised here; refused on each request if it is not
    /// one EO will use.
    pub address: String,
    /// This machine's device token, or none while signing in.
    pub token: Option<String>,
    /// What to do when the server stops accepting this machine's token (`session.markRevoked`).
    pub on_signed_out: Option<Rc<dyn Fn()>>,
    /// How long to wait. `DEFAULT_TIMEOUT_MS` when none.
    pub timeout_ms: Option<u64>,
}

/// `createServerClient`: the desktop's production transport, HTTP over a device token, on
/// reqwest.
///
/// A request is what Node's `fetch` sends for the TypeScript's: `POST <address>/ipc/<channel>`,
/// `content-type: application/json`, `authorization: Bearer <token>` where there is one, the body
/// `JSON.stringify({ payload })`, and the headers undici adds of its own (`accept: */*`,
/// `accept-language: *`, `sec-fetch-mode: cors`, `user-agent: node`), except `accept-encoding`,
/// since this client decodes no compressed answer (as the developer pack's Jira client does).
/// HTTP/1.1, no proxy, redirects followed (twenty, as undici's), no retry. The whole exchange, the answer's
/// body included, is held to the timeout, as the TypeScript's `AbortController` holds it.
pub struct ServerClient {
    address: String,
    token: Option<String>,
    on_signed_out: Option<Rc<dyn Fn()>>,
    timeout: Duration,
    client: reqwest::Client,
}

/// `{ ok: false, error: { message } }`.
fn failure(message: String) -> Value {
    json!({ "ok": false, "error": { "message": message } })
}

/// `problemFrom(response)`: the server's own sentence for a request it refused, or one naming the
/// status.
fn problem_from(status: u16, body: &[u8]) -> String {
    let said = serde_json::from_slice::<Value>(body).ok();
    let message = said
        .as_ref()
        .and_then(|body| body.get("error"))
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .filter(|message| !message.is_empty());
    match message {
        Some(message) => message.to_owned(),
        None => format!("That server answered {status}."),
    }
}

impl ServerClient {
    pub fn new(options: ServerClientOptions) -> Result<Self, String> {
        // rustls' `ring` provider, as the developer pack's Jira client installs it.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::limited(20))
            .retry(reqwest::retry::never())
            .build()
            .map_err(|error| format!("EO could not make its record client: {error}"))?;
        Ok(Self {
            address: server_address::normalize_server_address(options.address).unwrap_or_default(),
            token: options.token,
            on_signed_out: options.on_signed_out,
            timeout: Duration::from_millis(options.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS)),
            client,
        })
    }

    /// The address this client talks to, normalised.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// `request(channel, payload)`: the envelope. Never throws: a failure of its own is answered
    /// in the envelope a refusal arrives in, as "EO could not reach …".
    pub async fn request(&self, channel: &str, payload: &Value) -> Value {
        let refusal =
            server_address::server_address_refusal(self.address.clone()).unwrap_or(Value::Null);
        if let Value::String(refusal) = refusal {
            return failure(refusal);
        }
        if ipc::is_machine_channel(channel.to_owned()).unwrap_or(false) {
            return failure(format!(
                "\"{channel}\" is about this machine and is never asked of a server."
            ));
        }
        // Wrapped, so a channel taking `z.void()` is distinguishable from a body that never said
        // anything: `JSON.stringify({ payload: undefined })` is `{}`.
        let body = if is_undefined(payload) {
            "{}".to_owned()
        } else {
            json!({ "payload": payload }).to_string()
        };
        let url = format!("{}/ipc/{}", self.address, encode_component(channel));
        let exchange = async {
            let mut request = self
                .client
                .post(url.as_str())
                .header("content-type", "application/json");
            if let Some(token) = &self.token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let response = request
                .header("accept", "*/*")
                .header("accept-language", "*")
                .header("sec-fetch-mode", "cors")
                .header("user-agent", "node")
                .body(body)
                .send()
                .await
                // Node's fetch says no more than this of DNS, TLS, a refusal or a machine offline.
                .map_err(|_| "TypeError: fetch failed".to_owned())?;
            let status = response.status().as_u16();
            if status == 401 && self.token.is_some() {
                // Only when this machine presented something: a sign-in with no token that comes
                // back 401 is a password that was wrong, not a device that was turned out.
                if let Some(signed_out) = &self.on_signed_out {
                    signed_out();
                }
            }
            let bytes = response
                .bytes()
                .await
                .map_err(|_| "TypeError: terminated".to_owned())?;
            Ok::<_, String>((status, bytes))
        };
        let (status, bytes) = match tokio::time::timeout(self.timeout, exchange).await {
            Err(_) => {
                return failure(format!(
                    "EO could not reach {}: {} did not answer in time.",
                    self.address, self.address
                ));
            }
            Ok(Err(reason)) => {
                return failure(format!("EO could not reach {}: {reason}", self.address));
            }
            Ok(Ok(answered)) => answered,
        };
        if status == 401 || !(200..300).contains(&status) {
            return failure(problem_from(status, &bytes));
        }
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(envelope) => envelope,
            Err(error) => failure(format!(
                "EO could not reach {}: SyntaxError: {error}",
                self.address
            )),
        }
    }
}

impl RecordTransport for ServerClient {
    fn request<'a>(
        &'a self,
        channel: &'a str,
        payload: Value,
    ) -> LocalFuture<'a, Result<Value, String>> {
        Box::pin(async move { Ok(ServerClient::request(self, channel, &payload).await) })
    }
}

// ── The record ───────────────────────────────────────────────────────

/// `RecordAnswer<T>`: what the record answered, or why this device could not hear it.
#[derive(Debug, Clone, PartialEq)]
pub enum RecordAnswer {
    Answered(Value),
    Failed { unreachable: bool, problem: String },
}

impl RecordAnswer {
    /// As the TypeScript's object.
    pub fn to_json(&self) -> Value {
        match self {
            RecordAnswer::Answered(data) => {
                let mut out = Map::new();
                out.insert("ok".into(), Value::Bool(true));
                if !is_undefined(data) {
                    out.insert("data".into(), data.clone());
                }
                Value::Object(out)
            }
            RecordAnswer::Failed {
                unreachable,
                problem,
            } => json!({ "ok": false, "unreachable": unreachable, "problem": problem }),
        }
    }
}

/// How to reach the record, asked afresh every time: `None` is a signed-out desktop.
pub type TransportOf = Rc<dyn Fn() -> Option<Rc<dyn RecordTransport>>>;

/// `RemoteRecordOptions`, less the database (each call is handed its `Deps`).
pub struct RemoteRecordOptions {
    /// The replica, as the thing that writes it: this installation's one local record.
    pub local: Rc<LocalRecord>,
    pub transport: TransportOf,
    /// Which device this is, as the record's Devices list knows it.
    pub device_id: String,
    /// Called when the link changes state.
    pub on_sync_change: Option<Rc<dyn Fn()>>,
}

/// `createRemoteRecord(options)`.
pub struct RemoteRecord {
    local: Rc<LocalRecord>,
    transport: TransportOf,
    device_id: String,
    on_sync_change: Option<Rc<dyn Fn()>>,
}

/// `session()`: asks on one sign-in for as long as the caller holds it (EO-918).
pub struct Session<'r> {
    record: &'r RemoteRecord,
    transport: Rc<dyn RecordTransport>,
}

impl Session<'_> {
    pub async fn ask(
        &self,
        deps: Deps<'_>,
        channel: &str,
        payload: Value,
    ) -> Outcome<RecordAnswer> {
        self.record
            .ask_on(deps, &*self.transport, channel, payload)
            .await
    }
}

/// `{ ok: false, problem: unreachable ? reached : refused }`, the sentence each method writes.
fn said(
    answer: &RecordAnswer,
    unreachable: impl Fn(&str) -> String,
    refused: impl Fn(&str) -> String,
) -> String {
    match answer {
        RecordAnswer::Failed {
            unreachable: true,
            problem,
        } => unreachable(problem),
        RecordAnswer::Failed { problem, .. } => refused(problem),
        RecordAnswer::Answered(_) => String::new(),
    }
}

/// `asLease(lease)`.
fn as_lease(lease: &Value) -> Value {
    json!({
        "itemId": get(lease, "itemId"),
        "deviceId": get(lease, "deviceId"),
        "grantedAt": get(lease, "grantedAt"),
        "expiresAt": get(lease, "expiresAt"),
    })
}

/// `contentOf(version)`.
fn content_of(version: &Value) -> Value {
    if is_undefined(version) {
        return Value::Null;
    }
    json!({ "description": get(version, "description"), "body": get(version, "body"), "files": get(version, "files") })
}

/// A JSON object without the keys a destructuring took out.
fn without(value: &Value, keys: &[&str]) -> Value {
    let mut out = value.as_object().cloned().unwrap_or_default();
    for key in keys {
        out.shift_remove(*key);
    }
    Value::Object(out)
}

impl RemoteRecord {
    pub fn new(options: RemoteRecordOptions) -> Self {
        Self {
            local: options.local,
            transport: options.transport,
            device_id: options.device_id,
            on_sync_change: options.on_sync_change,
        }
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    fn changed(&self) {
        if let Some(changed) = &self.on_sync_change {
            changed();
        }
    }

    /// `ask(channel, payload)`: one request, marking the link as it goes.
    pub async fn ask(
        &self,
        deps: Deps<'_>,
        channel: &str,
        payload: Value,
    ) -> Outcome<RecordAnswer> {
        let Some(transport) = (self.transport)() else {
            return Ok(RecordAnswer::Failed {
                unreachable: false,
                problem: "This desktop is not signed in to a record.".into(),
            });
        };
        self.ask_on(deps, &*transport, channel, payload).await
    }

    async fn ask_on(
        &self,
        deps: Deps<'_>,
        transport: &dyn RecordTransport,
        channel: &str,
        payload: Value,
    ) -> Outcome<RecordAnswer> {
        let answer = match transport.request(channel, payload).await {
            Ok(answer) => answer,
            Err(problem) => {
                // A transport that throws is the same event as one that answers "could not
                // reach": a record that is down must not be able to take the tick with it.
                if truthy(&deps.ask("markOffline", vec![json!(deps.now()), json!(problem)])?) {
                    self.changed();
                }
                return Ok(RecordAnswer::Failed {
                    unreachable: true,
                    problem,
                });
            }
        };
        if truthy(&get(&answer, "ok")) {
            if truthy(&deps.ask("markOnline", Vec::new())?) {
                self.changed();
            }
            return Ok(RecordAnswer::Answered(get(&answer, "data")));
        }
        let Some(message) = answer
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Err(Thrown(
                "Cannot read properties of undefined (reading 'message')".into(),
            ));
        };
        // "EO could not reach" is the sentence the client writes for a socket that never opened
        // or a request that timed out, and it is the one that means the link is down.
        let unreachable = message.starts_with("EO could not reach");
        if unreachable && truthy(&deps.ask("markOffline", vec![json!(deps.now()), json!(message)])?)
        {
            self.changed();
        }
        Ok(RecordAnswer::Failed {
            unreachable,
            problem: message,
        })
    }

    /// `linked()`: whether there is a record to reach at all.
    pub fn linked(&self) -> bool {
        (self.transport)().is_some()
    }

    /// `session()`: the transport read once, here, or none signed out.
    pub fn session(&self) -> Option<Session<'_>> {
        (self.transport)().map(|transport| Session {
            record: self,
            transport,
        })
    }

    /// `resolveOffer(offer)`: an offer against this replica's rows, or none.
    fn resolve_offer(&self, deps: Deps<'_>, offer: &Value) -> Outcome<Option<Value>> {
        let Some(item) = deps.get_item(&text_of(offer, "itemId"))? else {
            return Ok(None);
        };
        let agent_id = get(offer, "agentId");
        let agent = if agent_id.is_null() {
            Value::Null
        } else {
            let found = deps.ask("getAgent", vec![agent_id.clone()])?;
            if found.is_null() || is_undefined(&found) {
                Value::Null
            } else {
                found
            }
        };
        // An agent the record named and this replica does not have is not a builtin step, nor is
        // another agent of the kind put in its place (EO-877): the person is told, once.
        if !agent_id.is_null() && agent.is_null() {
            let offered = spread(offer, &[("agentId", agent_id)]);
            if truthy(&deps.ask("noticeOfferedAgentMissing", vec![item, offered])?) {
                deps.push("messages:changed", json!({}));
            }
            return Ok(None);
        }
        Ok(Some(json!({
            "item": item,
            "agent": agent,
            "action": get(offer, "action"),
            "stepId": get(offer, "stepId"),
        })))
    }

    /// `sendRun(runId)`: one run's row and its unsent transcript, to the record now (EO-482).
    async fn send_run(&self, deps: Deps<'_>, run_id: &str) -> Outcome<Result<(), (bool, String)>> {
        loop {
            let run = runs::get_run(deps.store, run_id)?;
            let bookmark = deps.ask("runSyncBookmark", vec![json!(run_id)])?;
            let Some(run) = run.filter(|_| !is_undefined(&bookmark)) else {
                return Ok(Err((false, "this desktop no longer has that run.".into())));
            };
            let synced = num(&get(&bookmark, "syncedSeq"));
            let events = entries(Some(&deps.ask(
                "listRunEventsFrom",
                vec![
                    json!(run_id),
                    eo_js::number_value(synced + 1.0),
                    json!(RUN_PAGE),
                ],
            )?));
            if events.is_empty() && get(&bookmark, "syncedStatus") == get(&run, "status") {
                return Ok(Ok(()));
            }
            let mut commands = vec![run_command_of(&run)?];
            if !events.is_empty() {
                commands.push(run_events_command(&run, synced, &events));
            }
            let answer = self
                .ask(
                    deps,
                    "record:apply",
                    json!({ "deviceId": self.device_id, "commands": commands }),
                )
                .await?;
            let data = match answer {
                RecordAnswer::Answered(data) => data,
                RecordAnswer::Failed {
                    unreachable,
                    problem,
                } => return Ok(Err((unreachable, problem))),
            };
            if let Some(refused) = entries(field(&data, "results"))
                .into_iter()
                .find(|one| !truthy(&get(one, "applied")))
            {
                let problem = present(&refused, "problem")
                    .map(js_text)
                    .unwrap_or_else(|| "the record did not take it.".into());
                return Ok(Err((false, problem)));
            }
            let reached = reached(synced, &events);
            deps.ask(
                "markRunSynced",
                vec![
                    get(&run, "id"),
                    eo_js::number_value(reached),
                    get(&run, "status"),
                ],
            )?;
            if (events.len() as i64) < RUN_PAGE {
                return Ok(Ok(()));
            }
        }
    }

    /// `offerWork(input)`: what the record leases this device, resolved against the replica.
    pub async fn offer_work(&self, deps: Deps<'_>, input: &Value) -> Outcome<Vec<Value>> {
        // A process that can run nothing has nothing to ask for; one with no capacity left does
        // ask, since the record may hold work no cap holds back (EO-616).
        if get(input, "capacity").is_null() {
            return Ok(Vec::new());
        }
        let answer = self
            .ask(
                deps,
                "record:work",
                json!({
                    "deviceId": get(input, "deviceId"),
                    "capacity": get(input, "capacity"),
                    // The runtimes this device cannot run (EO-796).
                    "blockedRuntimes": entries(present(input, "blockedRuntimes")),
                }),
            )
            .await?;
        let RecordAnswer::Answered(data) = answer else {
            return Ok(Vec::new());
        };
        let mut offers = Vec::new();
        for offer in entries(field(&data, "offers")) {
            let Some(dispatch) = self.resolve_offer(deps, &offer)? else {
                continue;
            };
            let lease = get(&offer, "lease");
            offers.push(json!({
                "dispatch": dispatch,
                "lease": {
                    "itemId": get(&lease, "itemId"),
                    "deviceId": get(&lease, "deviceId"),
                    "grantedAt": get(&lease, "grantedAt"),
                    "expiresAt": get(&lease, "expiresAt"),
                },
            }));
        }
        Ok(offers)
    }

    /// `personSpendToday(personId, since)`: nought when the record cannot be asked.
    pub async fn person_spend_today(
        &self,
        deps: Deps<'_>,
        person_id: &Value,
        since: &Value,
    ) -> Outcome<Value> {
        let answer = self
            .ask(
                deps,
                "record:spend",
                json!({ "personId": person_id, "since": since }),
            )
            .await?;
        Ok(match answer {
            RecordAnswer::Answered(data) => get(&data, "spentCents"),
            RecordAnswer::Failed { .. } => json!(0),
        })
    }

    /// `renewClaims(who, itemIds)`: nothing, rather than everything, when unreachable.
    pub async fn renew_claims(
        &self,
        deps: Deps<'_>,
        who: &Value,
        item_ids: &[Value],
    ) -> Outcome<Vec<Value>> {
        let answer = self
            .ask(
                deps,
                "record:renew",
                json!({ "deviceId": who, "itemIds": item_ids, "releaseOthers": false }),
            )
            .await?;
        Ok(match answer {
            RecordAnswer::Answered(data) => {
                entries(field(&data, "held")).iter().map(as_lease).collect()
            }
            RecordAnswer::Failed { .. } => Vec::new(),
        })
    }

    /// `releaseLease(lease)`: not retried and not queued.
    pub async fn release_lease(&self, deps: Deps<'_>, lease: &Value) -> Outcome<()> {
        self.ask(
            deps,
            "record:release",
            json!({ "deviceId": get(lease, "deviceId"), "itemId": get(lease, "itemId") }),
        )
        .await?;
        Ok(())
    }

    /// `releaseLeasesOf(who, stillHeld)`.
    pub async fn release_leases_of(
        &self,
        deps: Deps<'_>,
        who: &Value,
        still_held: Option<&[Value]>,
    ) -> Outcome<Vec<Value>> {
        let item_ids: Vec<Value> = still_held
            .unwrap_or_default()
            .iter()
            .map(|id| Value::String(js_text(id)))
            .collect();
        let answer = self
            .ask(
                deps,
                "record:renew",
                json!({ "deviceId": who, "itemIds": item_ids, "releaseOthers": true }),
            )
            .await?;
        Ok(match answer {
            RecordAnswer::Answered(data) => entries(field(&data, "released"))
                .iter()
                .map(as_lease)
                .collect(),
            RecordAnswer::Failed { .. } => Vec::new(),
        })
    }

    /// `createItemFromModule(request)`: asked of the record and never done here (EO-433).
    pub async fn create_item_from_module(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let run_id = get(request, "runId");
        let run = if run_id.is_null() {
            None
        } else {
            runs::get_run(deps.store, &js_text(&run_id))?
        };
        let Some(run) = run else {
            return Ok(json!({
                "created": false,
                "reason": "this run is not one the organisation's record can be told about, so nothing was created.",
            }));
        };
        let item = get(request, "item");
        let answer = self
            .ask(
                deps,
                "record:createItem",
                json!({
                    "deviceId": self.device_id,
                    "originItemId": get(&item, "id"),
                    "moduleId": get(&get(request, "module"), "id"),
                    "run": run_command_of(&run)?,
                    "creation": get(request, "creation"),
                    "atCap": get(request, "atCap"),
                }),
            )
            .await?;
        if let RecordAnswer::Answered(data) = answer {
            return Ok(data);
        }
        let key = text_of(&item, "key");
        Ok(json!({
            "created": false,
            "reason": said(
                &answer,
                |problem| format!("{key} belongs to your organisation's record, which could not be reached, so nothing was created: {problem}"),
                |problem| format!("your organisation's record did not create it: {problem}"),
            ),
        }))
    }

    /// `changeDependencies(request)`: judged and written by the record (EO-600), its answer
    /// written into the replica at once.
    pub async fn change_dependencies(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let item_id = get(request, "itemId");
        let answer = self
            .ask(
                deps,
                "record:changeDependencies",
                json!({
                    "deviceId": self.device_id,
                    "itemId": item_id,
                    "add": entries(field(request, "add")),
                    "remove": entries(field(request, "remove")),
                    "update": entries(present(request, "update")),
                    "why": or_null(request, "why"),
                }),
            )
            .await?;
        let data = match &answer {
            RecordAnswer::Answered(data) => data.clone(),
            RecordAnswer::Failed { .. } => {
                let key = deps
                    .get_item(&js_text(&item_id))?
                    .map(|item| get(&item, "key"))
                    .filter(|key| !key.is_null() && !is_undefined(key))
                    .map_or_else(|| "This ticket".to_owned(), |key| js_text(&key));
                return Ok(json!({
                    "ok": false,
                    "problem": said(
                        &answer,
                        |problem| format!("{key} belongs to your organisation's record, which could not be reached, so what it waits for was not changed: {problem}"),
                        |problem| format!("Your organisation's record did not change what {key} waits for: {problem}"),
                    ),
                }));
            }
        };
        if !truthy(&get(&data, "changed")) {
            let problem = get(&data, "problem");
            if problem.is_null() {
                return Ok(json!({ "ok": true, "dependencies": null }));
            }
            return Ok(failed_with(problem));
        }
        let item = get(&data, "item");
        let comment = get(&data, "comment");
        deps.transaction(|| {
            if !item.is_null() {
                deps.ask("upsertReplicaItem", vec![item.clone()])?;
            }
            if !comment.is_null()
                && comments::get_comment(deps.store, &text_of(&comment, "commentId"))?.is_none()
            {
                mirror_record_comment(deps, &self.local, &comment)?;
            }
            Ok(())
        })?;
        let said = get(&data, "dependencies");
        // The rules it changed (EO-778) are left out where none did.
        let dependencies = if said.is_null() {
            Value::Null
        } else {
            let mut out = Map::new();
            out.insert("added".into(), get(&said, "added"));
            out.insert("removed".into(), get(&said, "removed"));
            if let Some(updated) = field(&said, "updated") {
                out.insert("updated".into(), updated.clone());
            }
            out.insert("stillWaitsFor".into(), get(&said, "stillWaitsFor"));
            out.insert("freed".into(), get(&said, "freed"));
            Value::Object(out)
        };
        Ok(json!({ "ok": true, "dependencies": dependencies }))
    }

    /// `updateItemType(request)`: judged and written by the record (EO-735).
    pub async fn update_item_type(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let here = deps.ask("getItemType", vec![get(request, "id")])?;
        let label = if is_undefined(&here) {
            "That item type".to_owned()
        } else {
            present(&here, "label").map_or_else(|| "That item type".to_owned(), js_text)
        };
        let mut payload = Map::new();
        payload.insert("deviceId".into(), json!(self.device_id));
        for (key, value) in request.as_object().cloned().unwrap_or_default() {
            payload.insert(key, value);
        }
        let answer = self
            .ask(deps, "record:updateItemType", Value::Object(payload))
            .await?;
        let data = match &answer {
            RecordAnswer::Answered(data) => data.clone(),
            RecordAnswer::Failed { .. } => {
                return Ok(json!({
                    "type": null,
                    "problem": said(
                        &answer,
                        |problem| format!("“{label}” belongs to a project your organisation's record holds, which could not be reached, so it was not changed: {problem}"),
                        |problem| format!("Your organisation's record did not change “{label}”: {problem}"),
                    ),
                }));
            }
        };
        let kind = get(&data, "type");
        if kind.is_null() {
            let problem =
                present(&data, "problem").map_or_else(|| "it was refused.".to_owned(), js_text);
            return Ok(json!({
                "type": null,
                "problem": format!("Your organisation's record did not change “{label}”: {problem}"),
            }));
        }
        deps.ask("upsertReplicaItemType", vec![kind.clone()])?;
        let view = deps.ask("itemTypeViewOf", vec![get(&kind, "id")])?;
        Ok(json!({ "type": view, "problem": null }))
    }

    /// `sendMessage(input)`: written on the record, one to each admin (EO-726).
    pub async fn send_message(&self, deps: Deps<'_>, input: &Value) -> Outcome<Value> {
        let answer = self
            .ask(
                deps,
                "record:sendMessage",
                json!({ "deviceId": self.device_id, "message": input }),
            )
            .await?;
        let data = match &answer {
            RecordAnswer::Answered(data) => data.clone(),
            RecordAnswer::Failed { .. } => {
                return Ok(json!({
                    "ok": false,
                    "problem": said(
                        &answer,
                        |problem| format!("This project is on your organisation's record, which could not be reached, so its message was not sent: {problem}"),
                        |problem| format!("Your organisation's record did not send this project's message: {problem}"),
                    ),
                }));
            }
        };
        let problem = get(&data, "problem");
        if !problem.is_null() {
            return Ok(failed_with(problem));
        }
        let mut kept = Vec::new();
        for message in entries(field(&data, "mine")) {
            if deps.ask("upsertReplicaMessage", vec![message.clone()])? == json!("written") {
                kept.push(message);
            }
        }
        if !kept.is_empty() {
            deps.push("messages:changed", json!({}));
        }
        Ok(json!({ "ok": true, "messages": kept }))
    }

    /// `handleMessage(request)`: a press on a message the record holds (EO-726), sent to it.
    pub async fn handle_message(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let message_id = get(request, "messageId");
        // Absent is this desktop's own window, `null` the operator's key: `actingCaller` reads
        // the two apart, so the absence is carried as `undefined`.
        let acting = field(request, "actingDeviceId")
            .cloned()
            .unwrap_or_else(eo_js::undefined_value);
        // `openMessageOf` throws only its refusal (`MessageRefusal`), whose words are the answer.
        if let Err(Thrown(refusal)) = deps.ask("openMessageOf", vec![message_id.clone(), acting]) {
            return Ok(json!({ "ok": false, "problem": refusal }));
        }
        let mut press = Map::new();
        press.insert("deviceId".into(), json!(self.device_id));
        for key in ["messageId", "how", "answer"] {
            if let Some(value) = field(request, key) {
                press.insert(key.into(), value.clone());
            }
        }
        // A press made for the person by its assistant or an outside client goes on a channel of
        // its own, carrying who (EO-918).
        let delegate = field(request, "by")
            .filter(|by| get(by, "kind") != json!("person"))
            .cloned();
        let answer = match &delegate {
            None => {
                self.ask(deps, "record:handleMessage", Value::Object(press))
                    .await?
            }
            Some(by) => {
                press.insert("by".into(), by.clone());
                self.ask(deps, "record:handleMessageFor", Value::Object(press))
                    .await?
            }
        };
        let data = match answer {
            RecordAnswer::Answered(data) => data,
            RecordAnswer::Failed {
                unreachable: true,
                problem,
            } => {
                return Ok(json!({
                    "ok": false,
                    "problem": format!("This message is on your organisation's record, which could not be reached, so EO cannot say whether that was taken. The Inbox shows where the message stands once the record answers again: {problem}"),
                }));
            }
            RecordAnswer::Failed { problem, .. } => {
                if delegate.is_some() && problem == NO_DELEGATED_CHANNEL {
                    return Ok(json!({
                        "ok": false,
                        "problem": "Your organisation's record is older than this desktop and cannot keep who pressed for the person, so it did not take this press and nothing was changed by it. The message may already have been handled from another desktop; EO's Inbox shows where it stands, and the person can answer it there, or it can be answered here once the record is upgraded.",
                    }));
                }
                if delegate.is_some() && problem == not_a_desktop() {
                    return Ok(json!({
                        "ok": false,
                        "problem": "Your organisation's record does not take a press made for the person from this desktop's sign-in, which is older than that, so it did not take this press and nothing was changed by it. Sign this desktop in to the organisation again, then answer it here; or the person can answer it in EO's Inbox.",
                    }));
                }
                return Err(Thrown(format!(
                    "Your organisation's record did not take that: {problem}"
                )));
            }
        };
        let message = get(&data, "message");
        let problem = get(&data, "problem");
        if !message.is_null() {
            deps.ask("upsertReplicaMessage", vec![message.clone()])?;
            deps.push("messages:changed", json!({}));
        } else if truthy(&deps.ask("forgetMessage", vec![message_id])?) {
            deps.push("messages:changed", json!({}));
        }
        if !problem.is_null() || message.is_null() {
            let problem = if problem.is_null() {
                json!("Your organisation's record no longer has that message.")
            } else {
                problem
            };
            return Ok(failed_with(problem));
        }
        Ok(json!({ "ok": true, "message": message }))
    }

    /// `updateConflict(request)`: a held template update, read on the record (EO-534).
    pub async fn update_conflict(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let answer = self
            .ask(
                deps,
                "record:updateConflict",
                json!({ "pipelineId": get(request, "pipelineId") }),
            )
            .await?;
        if let RecordAnswer::Answered(data) = answer {
            return Ok(data);
        }
        // Nobody who could say was asked: never read as "nothing is held".
        Ok(json!({
            "conflict": null,
            "authoritative": false,
            "problem": said(
                &answer,
                |problem| format!("This pipeline's template update is held on your organisation's record, which could not be reached: {problem}"),
                |problem| format!("Your organisation's record did not answer about this pipeline's template update: {problem}"),
            ),
        }))
    }

    /// `templateStatus(request)`: a pipeline's template origin and update state (EO-536).
    pub async fn template_status(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let answer = self
            .ask(
                deps,
                "record:templateStatus",
                json!({ "pipelineId": get(request, "pipelineId") }),
            )
            .await?;
        if let RecordAnswer::Answered(data) = answer {
            return Ok(data);
        }
        // `{ ...NO_TEMPLATE_STATUS, problem }`.
        Ok(json!({
            "origin": null,
            "updated": null,
            "waiting": null,
            "problem": said(
                &answer,
                |problem| format!("This pipeline's template updates are held on your organisation's record, which could not be reached: {problem}"),
                |problem| format!("Your organisation's record did not answer about this pipeline's template: {problem}"),
            ),
        }))
    }

    /// `resolveUpdateConflict(request)`: resolved on the record (EO-534); nothing written here.
    pub async fn resolve_update_conflict(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let mut payload = without(request, &["onTheRecord", "createdBy"])
            .as_object()
            .cloned()
            .unwrap_or_default();
        payload.insert("deviceId".into(), json!(self.device_id));
        let answer = self
            .ask(deps, "record:resolveUpdateConflict", Value::Object(payload))
            .await?;
        if let RecordAnswer::Answered(data) = answer {
            return Ok(data);
        }
        Ok(json!({
            "resolved": false,
            "toVersion": null,
            "version": null,
            "problem": said(
                &answer,
                |problem| format!("This pipeline's template update is held on your organisation's record, which could not be reached, so nothing was resolved: {problem}"),
                |problem| format!("Your organisation's record did not resolve this pipeline's template update: {problem}"),
            ),
        }))
    }

    /// `updateConflictChat(request)`: the chat about an update conflict the record holds, asked of
    /// the record and kept here (EO-533).
    pub async fn update_conflict_chat(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let answered_by = get(request, "answeredBy");
        let assistant = if !answered_by.is_null()
            && !is_undefined(&answered_by)
            && get(&answered_by, "kind") == json!("here")
        {
            get(&answered_by, "agentId")
        } else {
            Value::Null
        };
        let mut payload = Map::new();
        payload.insert("conflictId".into(), get(request, "conflictId"));
        payload.insert(
            "answeringDeviceId".into(),
            if assistant.is_null() {
                Value::Null
            } else {
                json!(self.device_id)
            },
        );
        if let Some(comment_id) = field(request, "commentId") {
            payload.insert("commentId".into(), comment_id.clone());
        }
        let answer = self
            .ask(deps, "record:updateConflictChat", Value::Object(payload))
            .await?;
        let data = match &answer {
            RecordAnswer::Answered(data) => data.clone(),
            RecordAnswer::Failed { .. } => {
                return Ok(json!({
                    "ok": false,
                    "problem": said(
                        &answer,
                        |problem| format!("This template update is held on your organisation's record, which could not be reached: {problem}"),
                        |problem| format!("Your organisation's record did not open a chat for this template update: {problem}"),
                    ),
                }));
            }
        };
        let item = get(&data, "item");
        if item.is_null() {
            let problem = present(&data, "problem").cloned().unwrap_or_else(|| {
                json!("Your organisation's record did not open a chat for this template update.")
            });
            return Ok(failed_with(problem));
        }
        deps.ask("upsertReplicaItem", vec![item.clone()])?;
        let Some(copied) = deps.get_item(&text_of(&item, "id"))? else {
            return Ok(json!({
                "ok": false,
                "problem": "Your organisation's record opened a chat for this template update, but this desktop could not keep a copy yet. It arrives with the next sync.",
            }));
        };
        let brief = get(&data, "brief");
        let pipeline_id = get(&data, "pipelineId");
        let started = get(&data, "started");
        let first_turn = deps.transaction(|| {
            // The pipeline first: it is the chat's own state, which the pull does not carry.
            if !brief.is_null() && !pipeline_id.is_null() {
                deps.ask(
                    "recordAssistBoard",
                    vec![
                        copied.clone(),
                        get(&brief, "commentId"),
                        pipeline_id.clone(),
                    ],
                )?;
            }
            // The brief as the pull would have written it, unless the pull already did.
            if !brief.is_null()
                && comments::get_comment(deps.store, &text_of(&brief, "commentId"))?.is_none()
            {
                mirror_record_comment(deps, &self.local, &brief)?;
            }
            // `brief !== null && firstTurn && assistant !== null && askAgentAbout(…)`.
            if brief.is_null() {
                return Ok(Value::Bool(false));
            }
            let first = get(&data, "firstTurn");
            if !truthy(&first) {
                return Ok(first);
            }
            if assistant.is_null() {
                return Ok(Value::Bool(false));
            }
            Ok(Value::Bool(comments::ask_agent_about(
                deps.store,
                &text_of(&brief, "commentId"),
                &js_text(&assistant),
            )?))
        })?;
        let chat = deps.get_item(&text_of(&copied, "id"))?.unwrap_or(copied);
        let mut out = Map::new();
        out.insert("ok".into(), Value::Bool(true));
        out.insert("chat".into(), chat);
        if !is_undefined(&started) {
            out.insert("started".into(), started);
        }
        if !is_undefined(&first_turn) {
            out.insert("firstTurn".into(), first_turn);
        }
        Ok(Value::Object(out))
    }

    /// `writeMemory(request)`: a write to a moved project's memory, asked of the record and never
    /// made here (EO-482). A note sends its run ahead of it.
    pub async fn write_memory(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let Some(write) = as_memory_write(deps, request)? else {
            return Ok(json!({
                "ok": false,
                "problem": "That workspace belongs to no project your organisation's record holds, so nothing was saved.",
            }));
        };
        let mut run = Value::Null;
        if get(request, "op") == json!("note") {
            // The entries a note replaces are held to the run's workspaces here (EO-594).
            let problem = deps.ask(
                "supersedeProblem",
                vec![
                    present(request, "replaces")
                        .cloned()
                        .unwrap_or_else(|| json!([])),
                    present(request, "scopes")
                        .cloned()
                        .unwrap_or_else(|| json!([])),
                ],
            )?;
            if !problem.is_null() {
                return Ok(failed_with(problem));
            }
            let Some(held) = runs::get_run(deps.store, &text_of(request, "runId"))? else {
                return Ok(json!({
                    "ok": false,
                    "problem": "This run is not one your organisation's record can be told about, so the note was not saved.",
                }));
            };
            // The run, and every line of it this device has not yet sent, before the note.
            if let Err((unreachable, problem)) = self.send_run(deps, &text_of(&held, "id")).await? {
                return Ok(json!({
                    "ok": false,
                    "problem": if unreachable {
                        format!("This project's memory is kept by your organisation's record, which could not be reached, so nothing was saved: {problem}")
                    } else {
                        format!("Your organisation's record did not take the run that wrote it, so nothing was saved: {problem}")
                    },
                }));
            }
            run = run_command_of(&held)?;
        }
        let answer = self
            .ask(
                deps,
                "record:memory",
                json!({ "deviceId": self.device_id, "write": write, "run": run }),
            )
            .await?;
        let data = match &answer {
            RecordAnswer::Answered(data) => data.clone(),
            RecordAnswer::Failed { .. } => {
                return Ok(json!({
                    "ok": false,
                    "problem": said(
                        &answer,
                        |problem| format!("This project's memory is kept by your organisation's record, which could not be reached, so nothing was saved: {problem}"),
                        |problem| format!("Your organisation's record did not save it: {problem}"),
                    ),
                }));
            }
        };
        deps.ask("copyRecordMemories", vec![get(&data, "changed")])?;
        Ok(get(&data, "result"))
    }

    /// `memoryConsolidations(scope)`: the record's history of the scope, every page of it
    /// (EO-545), or this replica's where the record cannot be asked.
    pub async fn memory_consolidations(&self, deps: Deps<'_>, scope: &Value) -> Outcome<Value> {
        let mut all = Vec::new();
        let mut before: Option<Value> = None;
        loop {
            let mut payload = Map::new();
            payload.insert("scope".into(), scope.clone());
            if let Some(before) = &before {
                payload.insert("before".into(), before.clone());
            }
            let answer = self
                .ask(deps, "record:memoryConsolidations", Value::Object(payload))
                .await?;
            let RecordAnswer::Answered(data) = answer else {
                return deps.ask("listConsolidations", vec![scope.clone()]);
            };
            let page = entries(field(&data, "consolidations"));
            let empty = page.is_empty();
            all.extend(page);
            let next = get(&data, "next");
            // A record that does not move forward has nothing more to give.
            let stalled = before.as_ref().is_some_and(|before| {
                get(&next, "startedAt") == get(before, "startedAt")
                    && get(&next, "id") == get(before, "id")
            });
            if next.is_null() || empty || stalled {
                return Ok(Value::Array(all));
            }
            before = Some(next);
        }
    }

    /// `restoreSkillVersion(request)`: restored on the record that holds the skill (EO-728), and
    /// copied here through the replica's own rule.
    pub async fn restore_skill_version(&self, deps: Deps<'_>, request: &Value) -> Outcome<Value> {
        let content = content_of(&deps.ask(
            "skillVersionOf",
            vec![get(request, "id"), get(request, "versionId")],
        )?);
        let answer = self
            .ask(
                deps,
                "record:restoreSkillVersion",
                json!({
                    "deviceId": self.device_id,
                    "skillId": get(request, "id"),
                    "versionId": get(request, "versionId"),
                    "agentId": or_null(request, "actingAgentId"),
                    "content": content,
                }),
            )
            .await?;
        let data = match &answer {
            RecordAnswer::Answered(data) => data.clone(),
            RecordAnswer::Failed { .. } => {
                return Ok(json!({
                    "skill": null,
                    "problem": said(
                        &answer,
                        |problem| format!("This skill is on your organisation's record, which could not be reached, so nothing was restored: {problem}"),
                        |problem| format!("Your organisation's record did not restore it: {problem}"),
                    ),
                }));
            }
        };
        let skill = get(&data, "skill");
        if skill.is_null() {
            let problem = present(&data, "problem")
                .cloned()
                .unwrap_or_else(|| json!("Your organisation's record did not restore it."));
            return Ok(json!({ "skill": null, "problem": problem }));
        }
        let project_id = get(&skill, "projectId");
        let copy = without(&skill, &["projectId"]);
        let taken = deps.ask("upsertReplicaSkill", vec![copy.clone(), project_id.clone()])?;
        let ok = truthy(&get(&taken, "ok"));
        if !ok {
            // `projectId ?? undefined`, which JSON writes as null.
            let project = if is_undefined(&project_id) {
                Value::Null
            } else {
                project_id
            };
            deps.ask(
                "holdSkillCopy",
                vec![copy.clone(), project, get(&taken, "problem")],
            )?;
        }
        deps.push("config:changed", json!({}));
        if !ok {
            return Ok(json!({
                "skill": null,
                "problem": format!("Your organisation's record restored it, but it is not on this machine yet: {}", text_of(&taken, "problem")),
            }));
        }
        let held = deps.ask("getSkill", vec![get(&copy, "id")])?;
        Ok(
            json!({ "skill": if is_undefined(&held) { Value::Null } else { held }, "problem": null }),
        )
    }

    /// `restoreMemoryConsolidation(consolidationId)`: undone on the record that made it.
    pub async fn restore_memory_consolidation(
        &self,
        deps: Deps<'_>,
        consolidation_id: &Value,
    ) -> Outcome<Value> {
        let answer = self
            .ask(
                deps,
                "record:restoreMemoryConsolidation",
                json!({ "deviceId": self.device_id, "consolidationId": consolidation_id }),
            )
            .await?;
        let data = match &answer {
            RecordAnswer::Answered(data) => data.clone(),
            RecordAnswer::Failed { .. } => {
                return Ok(json!({
                    "ok": false,
                    "problem": said(
                        &answer,
                        |problem| format!("This consolidation is on your organisation's record, which could not be reached, so nothing was restored: {problem}"),
                        |problem| format!("Your organisation's record did not restore it: {problem}"),
                    ),
                }));
            }
        };
        deps.ask("copyRecordMemories", vec![get(&data, "changed")])?;
        Ok(get(&data, "result"))
    }

    /// `applyTransition(command)`: the local record's, which is `transitionItem` (invariant 1).
    pub fn apply_transition(&self, deps: Deps<'_>, command: &Value) -> Outcome<Value> {
        self.local.apply_transition(deps.store, command)
    }

    /// `appendRunEvent(runId, type, payload)`: not queued as a command; run events sync by
    /// `(runId, seq)` out of the table itself.
    pub fn append_run_event(
        &self,
        deps: Deps<'_>,
        run_id: &str,
        kind: &str,
        payload: &Value,
    ) -> Outcome<()> {
        self.local
            .append_run_event(deps.store, run_id, kind, payload)
    }

    /// `postComment(input)`: the local record's.
    pub fn post_comment(&self, deps: Deps<'_>, input: &Value) -> Outcome<Value> {
        self.local.post_comment(deps.store, input)
    }
}

/// `{ ok: false, problem }`, `problem` left out where it is `undefined`.
fn failed_with(problem: Value) -> Value {
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(false));
    if !is_undefined(&problem) {
        out.insert("problem".into(), problem);
    }
    Value::Object(out)
}

/// `NOT_A_DESKTOP`: what the record's door answers a delegated press from a sign-in it does not
/// know runs work (`server/http.ts`, EO-918).
fn not_a_desktop() -> String {
    ipc::not_a_desktop_refusal("record:handleMessageFor".into())
        .ok()
        .and_then(|refusal| {
            refusal
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

/// The last event's `seq`, or where the bookmark stood when there were none.
pub(crate) fn reached(synced: f64, events: &[Value]) -> f64 {
    if events.is_empty() {
        return synced;
    }
    events
        .last()
        .map(|event| get(event, "seq"))
        .filter(|seq| !seq.is_null() && !is_undefined(seq))
        .map_or(synced, |seq| num(&seq))
}

/// The `runEvents` command that carries a run's unsent lines.
pub(crate) fn run_events_command(run: &Value, synced: f64, events: &[Value]) -> Value {
    json!({
        "kind": "runEvents",
        "id": format!("{}:events:{}", text_of(run, "id"), eo_js::number_to_string(synced + 1.0)),
        "runId": get(run, "id"),
        "itemId": get(run, "itemId"),
        "events": events
            .iter()
            .map(|event| json!({
                "seq": get(event, "seq"),
                "ts": get(event, "ts"),
                "type": get(event, "type"),
                "payload": get(event, "payload"),
            }))
            .collect::<Vec<_>>(),
    })
}

/// `asMemoryWrite(request)`: a write as it travels, or none where this desktop cannot say which
/// project a person's new entry belongs to.
fn as_memory_write(deps: Deps<'_>, request: &Value) -> Outcome<Option<Value>> {
    match get(request, "op").as_str() {
        Some("note") => {
            let mut out = Map::new();
            out.insert("op".into(), json!("note"));
            out.insert("itemId".into(), get(&get(request, "item"), "id"));
            out.insert("scope".into(), get(request, "scope"));
            out.insert("body".into(), get(request, "body"));
            out.insert(
                "extracted".into(),
                Value::Bool(get(request, "extracted") == Value::Bool(true)),
            );
            out.insert(
                "replaces".into(),
                Value::Array(entries(present(request, "replaces"))),
            );
            if let Some(id) = field(request, "id") {
                out.insert("id".into(), id.clone());
            }
            Ok(Some(Value::Object(out)))
        }
        Some("add") => {
            let project_id = deps.ask("memoryScopeProjectId", vec![get(request, "scope")])?;
            if project_id.is_null() {
                return Ok(None);
            }
            Ok(Some(json!({
                "op": "add",
                "scope": get(request, "scope"),
                "projectId": project_id,
                "body": get(request, "body"),
            })))
        }
        _ => Ok(Some(request.clone())),
    }
}
