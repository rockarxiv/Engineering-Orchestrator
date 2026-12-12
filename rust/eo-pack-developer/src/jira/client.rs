//! The Jira REST surface the outbox and the pull use (`packs/developer/jira/client.ts`,
//! `cloud.ts`, `dataCenter.ts`), over HTTP/1.1 with reqwest.
//!
//! The developer pack's (rust/W8.md P4): the calls the outbox's Jira channel, the pull, the
//! `jira:*` channels and an item's deletion make. `createIssue` and `deleteComment`, which nothing
//! in Rust calls, are not here.
//!
//! A request is what Node's `fetch` sends for the TypeScript's: the same method, URL, body and
//! headers — `Authorization`, `Accept`, `Content-Type` beside a body that is not a form,
//! `X-Atlassian-Token` on an upload — and the headers undici adds of its own (`accept-language:
//! *`, `sec-fetch-mode: cors`, `user-agent: node`), except `accept-encoding`, since this client
//! decodes no compressed answer. HTTP/1.1, no proxy, redirects followed (twenty, as undici's), no
//! retry, a 10 s connect timeout and 300 s between reads (undici's `connectTimeout`,
//! `headersTimeout` and `bodyTimeout`). Every error says what the TypeScript's says: Jira's
//! answer through `describeFailure`, and a request that never reached Jira as `fetch failed`.

use std::time::Duration;

use serde_json::{Map, Value, json};

/// `JiraFlavour`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavour {
    Cloud,
    DataCenter,
}

impl Flavour {
    /// `/rest/api/3` on Cloud, `/rest/api/2` on Data Center.
    fn api(self) -> &'static str {
        match self {
            Flavour::Cloud => "/rest/api/3",
            Flavour::DataCenter => "/rest/api/2",
        }
    }
}

/// `JiraConnection`: a site and its token.
#[derive(Debug, Clone)]
pub struct Connection {
    pub base_url: String,
    pub flavour: Flavour,
    pub email: Option<String>,
    pub token: String,
}

/// `JiraError`: Jira answered and said no (`status` its status), or was never reached (0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JiraError {
    pub message: String,
    pub status: u16,
    pub url: String,
}

impl std::fmt::Display for JiraError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// `JiraIssue`.
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub id: Value,
    pub key: Value,
    pub summary: String,
    pub description: String,
    pub issue_type: String,
    pub status: String,
    pub parent_key: Option<String>,
    pub updated: String,
}

impl Issue {
    /// The issue as `JiraIssueSchema` parses it out of a channel's answer: its keys in the
    /// schema's order, `updated` left out.
    pub fn view(&self) -> Value {
        json!({
            "id": self.id,
            "key": self.key,
            "summary": self.summary,
            "description": self.description,
            "issueType": self.issue_type,
            "status": self.status,
            "parentKey": self.parent_key,
        })
    }

    /// `issue.key`, as text.
    pub fn key_text(&self) -> String {
        match &self.key {
            Value::Null => String::new(),
            other => js_string(other),
        }
    }

    /// `issue.id`, as text.
    pub fn id_text(&self) -> String {
        match &self.id {
            Value::Null => String::new(),
            other => js_string(other),
        }
    }
}

/// `JiraComment`: as much of a comment as EO uses, its body flattened to text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub body: String,
    pub author: String,
}

/// `JiraTransition`: its id, where it leads, and what its screen asks for (`toField`'s shape).
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub id: Value,
    pub to_status: String,
    pub fields: Vec<Value>,
}

/// `JiraAttachment`.
#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub id: String,
    pub filename: String,
    pub mime_type: String,
    pub size: f64,
    pub content_url: String,
    pub created: String,
}

/// What a request sends: its method, its path (or a whole URL), its body, and headers of its own.
pub struct Request {
    pub method: reqwest::Method,
    pub path: String,
    pub body: Body,
    pub headers: Vec<(&'static str, String)>,
}

/// A request's body: none, JSON text (`JSON.stringify`), or a form's bytes and its boundary.
pub enum Body {
    None,
    Json(String),
    Form { bytes: Vec<u8>, boundary: String },
}

impl Request {
    pub fn get(path: String) -> Self {
        Self {
            method: reqwest::Method::GET,
            path,
            body: Body::None,
            headers: Vec::new(),
        }
    }

    pub fn post(path: String, body: &Value) -> Self {
        Self {
            method: reqwest::Method::POST,
            path,
            body: Body::Json(body.to_string()),
            headers: Vec::new(),
        }
    }

    pub fn delete(path: String) -> Self {
        Self {
            method: reqwest::Method::DELETE,
            path,
            body: Body::None,
            headers: Vec::new(),
        }
    }
}

/// The parts of a request reqwest is asked to send, in order: what [`request_parts`] decides, so
/// it can be held to the TypeScript's without a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The URL and headers `requestResponse` gives `fetch`, and the body.
pub fn request_parts(connection: &Connection, request: &Request) -> Parts {
    let base = normalise_base_url(&connection.base_url);
    let url = if is_absolute(&request.path) {
        request.path.clone()
    } else {
        format!("{base}{}", request.path)
    };
    // `{ Authorization, Accept, …(a body that is not a form ? Content-Type : {}), ...init.headers }`:
    // a later header of the same name replaces an earlier one in place.
    let mut headers: Vec<(String, String)> = vec![
        ("Authorization".into(), auth_header(connection)),
        ("Accept".into(), "application/json".into()),
    ];
    let body = match &request.body {
        Body::None => Vec::new(),
        Body::Json(text) => {
            headers.push(("Content-Type".into(), "application/json".into()));
            text.clone().into_bytes()
        }
        Body::Form { bytes, .. } => bytes.clone(),
    };
    for (name, value) in &request.headers {
        match headers
            .iter_mut()
            .find(|(held, _)| held.eq_ignore_ascii_case(name))
        {
            Some(held) => held.1 = value.clone(),
            None => headers.push(((*name).to_owned(), value.clone())),
        }
    }
    // What undici adds: the form's own content type, then its defaults.
    if let Body::Form { boundary, .. } = &request.body {
        headers.push((
            "content-type".into(),
            format!("multipart/form-data; boundary={boundary}"),
        ));
    }
    for (name, value) in [
        ("accept-language", "*"),
        ("sec-fetch-mode", "cors"),
        ("user-agent", "node"),
    ] {
        if !headers
            .iter()
            .any(|(held, _)| held.eq_ignore_ascii_case(name))
        {
            headers.push((name.into(), value.into()));
        }
    }
    Parts {
        method: request.method.to_string(),
        url,
        headers,
        body,
    }
}

/// `/^https?:\/\//i`.
fn is_absolute(path: &str) -> bool {
    let lower = path.get(..8).unwrap_or(path).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// `normaliseBaseUrl`, the gated port's.
pub fn normalise_base_url(base_url: &str) -> String {
    desktop_packs_developer_jira_rs::port::normalise_base_url(base_url.to_owned())
        .unwrap_or_else(|_| base_url.to_owned())
}

/// `authHeader`, the gated port's.
pub fn auth_header(connection: &Connection) -> String {
    let flavour = match connection.flavour {
        Flavour::Cloud => "cloud",
        Flavour::DataCenter => "datacenter",
    };
    desktop_packs_developer_jira_rs::port::auth_header(json!({
        "flavour": flavour,
        "email": connection.email,
        "token": connection.token,
    }))
    .unwrap_or_default()
}

/// `encodeURIComponent`.
pub fn encode_component(text: &str) -> String {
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

/// `text.slice(0, n)`: the first `n` UTF-16 units, a pair cut in half written as U+FFFD, as
/// SQLite is handed a lone surrogate.
pub fn js_slice(text: &str, n: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// `text.length`.
pub fn js_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `String(value)` for what a JSON value can be.
pub fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(_) => {
            eo_core::ported::js::number(eo_core::ported::js::to_number(value)).to_string()
        }
        Value::String(text) => text.clone(),
        Value::Array(entries) => entries
            .iter()
            .map(|entry| match entry {
                Value::Null => String::new(),
                other => js_string(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `describeFailure`: Jira's own words where it gave some, behind what the status means.
pub fn describe_failure(status: u16, text: &str, url: &str) -> JiraError {
    let mut detail = js_slice(text, 400);
    if let Ok(body) = serde_json::from_str::<Value>(text)
        && let Some(messages) = failure_messages(&body)
        && !messages.is_empty()
    {
        detail = messages.join("; ");
    }
    let prefix = match status {
        401 => "Jira rejected the credentials".to_owned(),
        403 => "Jira accepted the credentials but refused the request".to_owned(),
        404 => "Jira has no such thing".to_owned(),
        other => format!("Jira returned {other}"),
    };
    JiraError {
        message: if detail.is_empty() {
            prefix
        } else {
            format!("{prefix}: {detail}")
        },
        status,
        url: url.to_owned(),
    }
}

/// `[...(body.errorMessages ?? []), ...Object.entries(body.errors ?? {}).map(…)]`, or `None` where
/// reading it throws (and the raw text stands).
fn failure_messages(body: &Value) -> Option<Vec<String>> {
    // `body.errorMessages` of `null` throws; of anything else that is not an object, reads nothing.
    let fields = match body {
        Value::Null => return None,
        Value::Object(fields) => fields,
        _ => return Some(Vec::new()),
    };
    let mut messages = Vec::new();
    match fields.get("errorMessages") {
        None | Some(Value::Null) => {}
        Some(Value::Array(entries)) => messages.extend(entries.iter().map(js_string)),
        // A string spreads into its characters; anything else is not iterable, and throws.
        Some(Value::String(text)) => messages.extend(text.chars().map(String::from)),
        Some(_) => return None,
    }
    let entries: Vec<(String, String)> = match fields.get("errors") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(errors)) => errors
            .iter()
            .map(|(field, message)| (field.clone(), js_string(message)))
            .collect(),
        Some(Value::Array(errors)) => errors
            .iter()
            .enumerate()
            .map(|(index, message)| (index.to_string(), js_string(message)))
            .collect(),
        Some(Value::String(text)) => text
            .chars()
            .enumerate()
            .map(|(index, letter)| (index.to_string(), letter.to_string()))
            .collect(),
        Some(_) => Vec::new(),
    };
    messages.extend(
        entries
            .into_iter()
            .map(|(field, message)| format!("{field}: {message}")),
    );
    Some(messages)
}

/// What a JSON request answered: nothing (a 204, or an empty body), or the parsed body.
pub fn parse_answer(status: u16, text: &str, url: &str) -> Result<Option<Value>, JiraError> {
    if status == 204 || text.is_empty() {
        return Ok(None);
    }
    serde_json::from_str(text).map(Some).map_err(|_| JiraError {
        message: format!(
            "Jira returned a {status} that was not JSON. The address may point at something in front of Jira, such as a login page or a proxy: {}",
            js_slice(text, 200)
        ),
        status,
        url: url.to_owned(),
    })
}

/// `response.text()`: UTF-8, invalid sequences replaced, a leading byte-order mark dropped.
fn decode(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()
}

/// One client for the life of the subsystem.
pub struct Http {
    client: reqwest::Client,
}

impl Http {
    pub fn new() -> Result<Self, String> {
        // rustls' `ring` provider, for every client in the process; a second install finds it
        // there already, which is as good.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(300))
            .redirect(reqwest::redirect::Policy::limited(20))
            .retry(reqwest::retry::never())
            .build()
            .map_err(|error| format!("EO could not make its Jira client: {error}"))?;
        Ok(Self { client })
    }

    /// `requestResponse`: the answer, or why there was none to read. A status that is not ok is
    /// read here and described.
    async fn respond(
        &self,
        connection: &Connection,
        request: &Request,
    ) -> Result<reqwest::Response, JiraError> {
        let parts = request_parts(connection, request);
        let mut builder = self
            .client
            .request(request.method.clone(), parts.url.as_str());
        for (name, value) in &parts.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if !matches!(request.body, Body::None) {
            builder = builder.body(parts.body);
        }
        let response = builder.send().await.map_err(|_| JiraError {
            // Node's fetch says no more than this of DNS, TLS, a refusal or a machine offline.
            message: format!(
                "Could not reach {}: fetch failed",
                normalise_base_url(&connection.base_url)
            ),
            status: 0,
            url: parts.url.clone(),
        })?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let text = response
                .bytes()
                .await
                .map(|bytes| decode(&bytes))
                .unwrap_or_default();
            return Err(describe_failure(status, &text, &parts.url));
        }
        Ok(response)
    }

    /// `request<T>`: the parsed answer, or nothing.
    pub async fn json(
        &self,
        connection: &Connection,
        request: &Request,
    ) -> Result<Option<Value>, JiraError> {
        let response = self.respond(connection, request).await?;
        let status = response.status().as_u16();
        let url = response.url().to_string();
        let url = if url.is_empty() {
            normalise_base_url(&connection.base_url)
        } else {
            url
        };
        if status == 204 {
            return Ok(None);
        }
        // A body cut off part-way is undici's `terminated`.
        let bytes = response.bytes().await.map_err(|_| JiraError {
            message: "terminated".into(),
            status: 0,
            url: url.clone(),
        })?;
        parse_answer(status, &decode(&bytes), &url)
    }

    /// `readLimitedBytes` of `requestResponse`: the bytes, never more than `max_bytes` held.
    pub async fn bytes(
        &self,
        connection: &Connection,
        request: &Request,
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        let mut response = self
            .respond(connection, request)
            .await
            .map_err(|error| error.message)?;
        if let Some(declared) = response.content_length()
            && usize::try_from(declared).map_or(true, |declared| declared > max_bytes)
        {
            return Err(TOO_BIG.to_owned());
        }
        let mut data = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "terminated".to_owned())?
        {
            if data.len() + chunk.len() > max_bytes {
                return Err(TOO_BIG.to_owned());
            }
            data.extend_from_slice(&chunk);
        }
        Ok(data)
    }
}

/// `readLimitedBytes`' refusal.
const TOO_BIG: &str = "Jira attachment exceeds the 20 MB attachment limit.";

// ─── The calls ───

/// The fields an issue is read with: `updated` is what makes an incremental sync possible.
pub const ISSUE_FIELDS: &str = "summary,description,issuetype,status,parent,updated";

/// `transitions(key)`.
pub async fn transitions(
    http: &Http,
    connection: &Connection,
    key: &str,
) -> Result<Vec<Transition>, JiraError> {
    let expand = match connection.flavour {
        Flavour::Cloud => "",
        Flavour::DataCenter => "?expand=transitions.fields",
    };
    let path = format!(
        "{}/issue/{}/transitions{expand}",
        connection.flavour.api(),
        encode_component(key)
    );
    let answer = http.json(connection, &Request::get(path)).await?;
    Ok(read_transitions(answer.as_ref()))
}

/// `(result.transitions ?? []).map(…)`.
pub fn read_transitions(answer: Option<&Value>) -> Vec<Transition> {
    let Some(entries) = answer
        .and_then(|answer| answer.get("transitions"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    entries
        .iter()
        .map(|entry| {
            let name = entry.get("name").cloned().unwrap_or(Value::Null);
            let to_status = match entry.get("to").and_then(|to| to.get("name")) {
                Some(found) if !found.is_null() => found.clone(),
                _ => name,
            };
            let fields = entry
                .get("fields")
                .and_then(Value::as_object)
                .map(|fields| {
                    fields
                        .iter()
                        .map(|(id, raw)| {
                            let mut raw = raw.as_object().cloned().unwrap_or_default();
                            if raw.get("fieldId").is_none_or(Value::is_null) {
                                raw.insert("fieldId".into(), Value::String(id.clone()));
                            }
                            desktop_packs_developer_jira_rs::port::to_field(Value::Object(raw))
                                .unwrap_or(Value::Null)
                        })
                        .collect()
                })
                .unwrap_or_default();
            Transition {
                id: entry.get("id").cloned().unwrap_or(Value::Null),
                to_status: match to_status {
                    Value::Null => String::new(),
                    other => js_string(&other),
                },
                fields,
            }
        })
        .collect()
}

/// `transition(key, transitionId, fields?)`.
pub async fn transition(
    http: &Http,
    connection: &Connection,
    key: &str,
    transition_id: &Value,
    fields: Option<Value>,
) -> Result<(), JiraError> {
    let mut body = Map::new();
    body.insert("transition".into(), json!({ "id": transition_id }));
    if let Some(fields) = fields {
        body.insert("fields".into(), fields);
    }
    let path = format!(
        "{}/issue/{}/transitions",
        connection.flavour.api(),
        encode_component(key)
    );
    http.json(connection, &Request::post(path, &Value::Object(body)))
        .await?;
    Ok(())
}

/// `getIssue(key)`.
pub async fn get_issue(
    http: &Http,
    connection: &Connection,
    key: &str,
) -> Result<Issue, JiraError> {
    let path = format!(
        "{}/issue/{}?fields={ISSUE_FIELDS}",
        connection.flavour.api(),
        encode_component(key)
    );
    let answer = http.json(connection, &Request::get(path)).await?;
    Ok(to_issue(connection.flavour, answer.as_ref()))
}

/// `toIssue`: the fields EO reads, Cloud's description flattened from ADF.
pub fn to_issue(flavour: Flavour, raw: Option<&Value>) -> Issue {
    let field = |name: &str| {
        raw.and_then(|raw| raw.get("fields"))
            .and_then(|fields| fields.get(name))
    };
    let text = |value: Option<&Value>| match value {
        None | Some(Value::Null) => String::new(),
        Some(other) => js_string(other),
    };
    let description = match flavour {
        Flavour::Cloud => desktop_packs_developer_jira_rs::port::from_adf(
            field("description").cloned().unwrap_or(Value::Null),
        )
        .unwrap_or_default(),
        Flavour::DataCenter => text(field("description")),
    };
    Issue {
        id: raw
            .and_then(|raw| raw.get("id"))
            .cloned()
            .unwrap_or(Value::Null),
        key: raw
            .and_then(|raw| raw.get("key"))
            .cloned()
            .unwrap_or(Value::Null),
        summary: text(field("summary")),
        description: js_trim(&description),
        issue_type: text(field("issuetype").and_then(|kind| kind.get("name"))),
        status: text(field("status").and_then(|status| status.get("name"))),
        parent_key: match field("parent").and_then(|parent| parent.get("key")) {
            None | Some(Value::Null) => None,
            Some(key) => Some(js_string(key)),
        },
        updated: text(field("updated")),
    }
}

/// `String.prototype.trim`.
pub fn js_trim(text: &str) -> String {
    eo_core::ported::js_trim(text).to_owned()
}

/// `addComment(key, body)`: the id Jira gave it, or "".
pub async fn add_comment(
    http: &Http,
    connection: &Connection,
    key: &str,
    body: &str,
) -> Result<String, JiraError> {
    let sent = match connection.flavour {
        Flavour::Cloud => json!({
            "body": desktop_packs_developer_jira_rs::port::to_adf(body.to_owned()).unwrap_or(Value::Null)
        }),
        Flavour::DataCenter => json!({ "body": body }),
    };
    let path = format!(
        "{}/issue/{}/comment",
        connection.flavour.api(),
        encode_component(key)
    );
    let answer = http.json(connection, &Request::post(path, &sent)).await?;
    Ok(match answer.as_ref().and_then(|answer| answer.get("id")) {
        None | Some(Value::Null) => String::new(),
        Some(id) => js_string(id),
    })
}

/// `toAttachment`.
pub fn to_attachment(raw: &Value) -> Attachment {
    let text = |name: &str, otherwise: &str| match raw.get(name) {
        None | Some(Value::Null) => otherwise.to_owned(),
        Some(other) => js_string(other),
    };
    Attachment {
        id: text("id", ""),
        filename: text("filename", "attachment"),
        mime_type: text("mimeType", "application/octet-stream"),
        size: raw.get("size").and_then(Value::as_f64).unwrap_or(0.0),
        content_url: text("content", ""),
        created: text("created", ""),
    }
}

/// `uploadAttachment(key, input)`: one form part, as undici's `FormData` writes it.
pub async fn upload_attachment(
    http: &Http,
    connection: &Connection,
    key: &str,
    filename: &str,
    mime_type: &str,
    data: &[u8],
    boundary: String,
) -> Result<Attachment, String> {
    let path = format!(
        "{}/issue/{}/attachments",
        connection.flavour.api(),
        encode_component(key)
    );
    let request = Request {
        method: reqwest::Method::POST,
        path,
        body: Body::Form {
            bytes: form_body(&boundary, filename, mime_type, data),
            boundary,
        },
        headers: vec![("X-Atlassian-Token", "no-check".into())],
    };
    let answer = http
        .json(connection, &request)
        .await
        .map_err(|error| error.message)?;
    // `created[0]?.id`: an answer that is not a list has no first entry.
    match answer
        .as_ref()
        .and_then(Value::as_array)
        .and_then(|created| created.first())
    {
        Some(first) if first.get("id").is_some_and(eo_core::ported::js::truthy) => {
            Ok(to_attachment(first))
        }
        _ => Err("Jira accepted the upload but returned no attachment id.".to_owned()),
    }
}

/// `deleteAttachment(attachmentId)`.
pub async fn delete_attachment(
    http: &Http,
    connection: &Connection,
    attachment_id: &str,
) -> Result<(), JiraError> {
    let path = format!(
        "{}/attachment/{}",
        connection.flavour.api(),
        encode_component(attachment_id)
    );
    http.json(connection, &Request::delete(path)).await?;
    Ok(())
}

/// undici's boundary: `----formdata-undici-0` and eleven random digits.
pub fn form_boundary() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    let digits = (u64::from(nanos) * 104_729 + u64::from(std::process::id())) % 100_000_000_000;
    format!("----formdata-undici-0{digits:011}")
}

/// undici's `FormData` serialisation of one file (`extractBody`): the file name escaped as it
/// escapes one (`\n` → `%0A`, `\r` → `%0D`, `"` → `%22`) and left out when empty, and the type
/// as `new Blob(…, { type })` keeps it: lower-cased, or none at all when it holds a character
/// outside U+0020–U+007E.
pub fn form_body(boundary: &str, filename: &str, mime_type: &str, data: &[u8]) -> Vec<u8> {
    let escape = |text: &str| {
        text.replace('\n', "%0A")
            .replace('\r', "%0D")
            .replace('"', "%22")
    };
    let blob_type = if mime_type
        .chars()
        .all(|c| ('\u{20}'..='\u{7e}').contains(&c))
    {
        mime_type.to_ascii_lowercase()
    } else {
        String::new()
    };
    let named = if filename.is_empty() {
        String::new()
    } else {
        format!("; filename=\"{}\"", escape(filename))
    };
    let mut body = Vec::with_capacity(data.len() + 200);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"{named}\r\nContent-Type: {}\r\n\r\n",
            if blob_type.is_empty() {
                "application/octet-stream"
            } else {
                blob_type.as_str()
            }
        )
        .as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// `search(jql, limit)`: Cloud's POST to `search/jql`, Data Center's GET with its parameters.
pub async fn search(
    http: &Http,
    connection: &Connection,
    jql: &str,
    limit: u32,
) -> Result<Vec<Issue>, JiraError> {
    let request = match connection.flavour {
        Flavour::Cloud => Request::post(
            "/rest/api/3/search/jql".to_owned(),
            &json!({ "jql": jql, "maxResults": limit, "fields": ISSUE_FIELDS.split(',').collect::<Vec<_>>() }),
        ),
        Flavour::DataCenter => Request::get(format!(
            "/rest/api/2/search?jql={}&maxResults={limit}&fields={}",
            form_encode(jql),
            form_encode(ISSUE_FIELDS)
        )),
    };
    let answer = http.json(connection, &request).await?;
    Ok(answer
        .as_ref()
        .and_then(|answer| answer.get("issues"))
        .and_then(Value::as_array)
        .map(|issues| {
            issues
                .iter()
                .map(|raw| to_issue(connection.flavour, Some(raw)))
                .collect()
        })
        .unwrap_or_default())
}

/// `URLSearchParams`' serialisation of one value (`application/x-www-form-urlencoded`).
pub fn form_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b' ' => out.push('+'),
            byte if byte.is_ascii_alphanumeric() || matches!(byte, b'*' | b'-' | b'.' | b'_') => {
                out.push(char::from(byte));
            }
            byte => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `comments(key)`: every comment, oldest first, following the pages.
pub async fn comments(
    http: &Http,
    connection: &Connection,
    key: &str,
) -> Result<Vec<Comment>, JiraError> {
    let text = |value: Option<&Value>| match value {
        None | Some(Value::Null) => None,
        Some(other) => Some(js_string(other)),
    };
    let mut collected = Vec::new();
    let mut start_at: usize = 0;
    loop {
        let path = format!(
            "{}/issue/{}/comment?startAt={start_at}&maxResults=100&orderBy=created",
            connection.flavour.api(),
            encode_component(key)
        );
        let page = http.json(connection, &Request::get(path)).await?;
        let batch = page
            .as_ref()
            .and_then(|page| page.get("comments"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for raw in &batch {
            let author = raw.get("author");
            let named = text(author.and_then(|author| author.get("displayName")));
            let author = match connection.flavour {
                Flavour::Cloud => named,
                Flavour::DataCenter => {
                    named.or_else(|| text(author.and_then(|author| author.get("name"))))
                }
            }
            .unwrap_or_else(|| "someone in Jira".to_owned());
            let body = match connection.flavour {
                Flavour::Cloud => desktop_packs_developer_jira_rs::port::from_adf(
                    raw.get("body").cloned().unwrap_or(Value::Null),
                )
                .unwrap_or_default(),
                Flavour::DataCenter => text(raw.get("body")).unwrap_or_default(),
            };
            collected.push(Comment {
                id: text(raw.get("id")).unwrap_or_default(),
                body: js_trim(&body),
                author,
            });
        }
        start_at += batch.len();
        // `startAt >= (page.total ?? startAt)`.
        let total = page.as_ref().and_then(|page| page.get("total"));
        #[allow(clippy::cast_precision_loss)]
        let done = batch.is_empty()
            || match total {
                None | Some(Value::Null) => true,
                Some(total) => start_at as f64 >= eo_core::ported::js::to_number(total),
            };
        if done {
            break;
        }
    }
    Ok(collected)
}

/// `listAttachments(key)`: the issue's files, any with no id left out.
pub async fn list_attachments(
    http: &Http,
    connection: &Connection,
    key: &str,
) -> Result<Vec<Attachment>, JiraError> {
    let path = format!(
        "{}/issue/{}?fields=attachment",
        connection.flavour.api(),
        encode_component(key)
    );
    let answer = http.json(connection, &Request::get(path)).await?;
    Ok(answer
        .as_ref()
        .and_then(|answer| answer.get("fields"))
        .and_then(|fields| fields.get("attachment"))
        .and_then(Value::as_array)
        .map(|raw| {
            raw.iter()
                .map(to_attachment)
                .filter(|attachment| !attachment.id.is_empty())
                .collect()
        })
        .unwrap_or_default())
}

/// `downloadAttachment(attachment, maxBytes)`: the file's bytes from its content URL.
pub async fn download_attachment(
    http: &Http,
    connection: &Connection,
    attachment: &Attachment,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if attachment.content_url.is_empty() {
        return Err(format!(
            "Jira attachment {} has no content URL.",
            attachment.id
        ));
    }
    let mut request = Request::get(attachment.content_url.clone());
    request
        .headers
        .push(("Accept", "application/octet-stream".into()));
    http.bytes(connection, &request, max_bytes).await
}

// ─── What the `jira:*` channels and an item's deletion call (rust/W8.md P4) ───

/// `myself()`: who the credentials belong to, as `String(me.displayName || me.accountId)` reads
/// it. Data Center's has no `accountId`, so its `key` or `name` stands in.
pub async fn myself(http: &Http, connection: &Connection) -> Result<String, JiraError> {
    let path = format!("{}/myself", connection.flavour.api());
    let answer = http.json(connection, &Request::get(path)).await?;
    let Some(raw) = answer else {
        return Err(type_error("displayName"));
    };
    let field = |name: &str| raw.get(name).cloned().unwrap_or(Value::Null);
    let (display, account) = match connection.flavour {
        Flavour::Cloud => (field("displayName"), field("accountId")),
        Flavour::DataCenter => {
            let or = |first: Value, second: Value| if first.is_null() { second } else { first };
            let account = or(
                field("key"),
                or(field("name"), Value::String(String::new())),
            );
            let display = or(
                field("displayName"),
                or(field("name"), Value::String(String::new())),
            );
            (display, account)
        }
    };
    let chosen = if eo_core::ported::js::truthy(&display) {
        display
    } else {
        account
    };
    Ok(match chosen {
        Value::Null => "undefined".to_owned(),
        other => js_string(&other),
    })
}

/// What V8 says reading a field of an answer that was not there (`undefined.<name>`).
fn type_error(name: &str) -> JiraError {
    JiraError {
        message: format!("Cannot read properties of undefined (reading '{name}')"),
        status: 0,
        url: String::new(),
    }
}

/// `repository(key)`: the Jira project, as `${key} — ${name}` reads it.
pub async fn project(http: &Http, connection: &Connection, key: &str) -> Result<String, JiraError> {
    let path = format!(
        "{}/project/{}",
        connection.flavour.api(),
        encode_component(key)
    );
    let answer = http.json(connection, &Request::get(path)).await?;
    let Some(raw) = answer else {
        return Err(type_error("key"));
    };
    let text = |name: &str| match raw.get(name) {
        None | Some(Value::Null) => "undefined".to_owned(),
        Some(other) => js_string(other),
    };
    Ok(format!("{} — {}", text("key"), text("name")))
}

/// `children(key)`: an epic's or a parent's issues, oldest first.
pub async fn children(
    http: &Http,
    connection: &Connection,
    key: &str,
) -> Result<Vec<Issue>, JiraError> {
    let jql = match connection.flavour {
        Flavour::Cloud => format!("parent = \"{key}\" ORDER BY created ASC"),
        Flavour::DataCenter => {
            format!("(\"Epic Link\" = \"{key}\" OR parent = \"{key}\") ORDER BY created ASC")
        }
    };
    search(http, connection, &jql, 100).await
}

/// `toField` of one raw field, keyed by `id` where it names none of its own.
fn field_of(id: Option<&str>, raw: &Value) -> Value {
    let mut raw = raw.as_object().cloned().unwrap_or_default();
    if let Some(id) = id
        && raw.get("fieldId").is_none_or(Value::is_null)
    {
        raw.insert("fieldId".into(), Value::String(id.to_owned()));
    }
    desktop_packs_developer_jira_rs::port::to_field(Value::Object(raw)).unwrap_or(Value::Null)
}

/// `name.toLowerCase() === issueType.toLowerCase()`.
fn same_name(name: Option<&Value>, issue_type: &str) -> bool {
    name.and_then(Value::as_str)
        .is_some_and(|name| name.to_lowercase() == issue_type.to_lowercase())
}

/// `createMeta(projectKey, issueType)`: what Jira requires to create this issue type here.
pub async fn create_meta(
    http: &Http,
    connection: &Connection,
    project_key: &str,
    issue_type: &str,
) -> Result<Vec<Value>, JiraError> {
    match connection.flavour {
        Flavour::Cloud => {
            let path = format!(
                "/rest/api/3/issue/createmeta/{}/issuetypes",
                encode_component(project_key)
            );
            let types = http.json(connection, &Request::get(path)).await?;
            let Some(types) = types else {
                return Err(type_error("issueTypes"));
            };
            let found = types
                .get("issueTypes")
                .and_then(Value::as_array)
                .and_then(|types| {
                    types
                        .iter()
                        .find(|entry| same_name(entry.get("name"), issue_type))
                });
            let Some(found) = found else {
                return Ok(Vec::new());
            };
            let id = match found.get("id") {
                None | Some(Value::Null) => "undefined".to_owned(),
                Some(id) => js_string(id),
            };
            let path = format!(
                "/rest/api/3/issue/createmeta/{}/issuetypes/{}",
                encode_component(project_key),
                encode_component(&id)
            );
            let answer = http.json(connection, &Request::get(path)).await?;
            let Some(answer) = answer else {
                return Err(type_error("fields"));
            };
            Ok(answer
                .get("fields")
                .and_then(Value::as_array)
                .map(|fields| fields.iter().map(|raw| field_of(None, raw)).collect())
                .unwrap_or_default())
        }
        Flavour::DataCenter => {
            let path = format!(
                "/rest/api/2/issue/createmeta?projectKeys={}&issuetypeNames={}&expand={}",
                form_encode(project_key),
                form_encode(issue_type),
                form_encode("projects.issuetypes.fields")
            );
            let answer = http.json(connection, &Request::get(path)).await?;
            let Some(answer) = answer else {
                return Err(type_error("projects"));
            };
            let found = answer
                .get("projects")
                .and_then(Value::as_array)
                .and_then(|projects| projects.first())
                .and_then(|project| project.get("issuetypes"))
                .and_then(Value::as_array)
                .and_then(|types| {
                    types.iter().find(|entry| {
                        let name = entry.get("name").cloned().unwrap_or(Value::from(""));
                        same_name(Some(&name), issue_type)
                    })
                });
            Ok(found
                .and_then(|found| found.get("fields"))
                .and_then(Value::as_object)
                .map(|fields| {
                    fields
                        .iter()
                        .map(|(id, raw)| field_of(Some(id), raw))
                        .collect()
                })
                .unwrap_or_default())
        }
    }
}

/// `statuses(projectKey)`: every status name the project's workflows have, once each, sorted as
/// JavaScript's `sort` sorts (by UTF-16 units).
pub async fn statuses(
    http: &Http,
    connection: &Connection,
    project_key: &str,
) -> Result<Vec<String>, JiraError> {
    let path = format!(
        "{}/project/{}/statuses",
        connection.flavour.api(),
        encode_component(project_key)
    );
    let answer = http.json(connection, &Request::get(path)).await?;
    let Some(Value::Array(types)) = answer else {
        return Err(JiraError {
            message: "raw.flatMap is not a function".to_owned(),
            status: 0,
            url: String::new(),
        });
    };
    let mut names: Vec<String> = Vec::new();
    for kind in &types {
        for status in kind
            .get("statuses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = match status.get("name") {
                None | Some(Value::Null) => String::new(),
                Some(name) => js_string(name),
            };
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    Ok(names)
}

/// `deleteIssue(key)`: the issue and its sub-tasks (`deleteSubtasks`, true unless asked).
/// `deleteComment(key, commentId)` (KAN-30): one comment removed from an issue (W8 C2's
/// `comments:delete`).
pub async fn delete_comment(
    http: &Http,
    connection: &Connection,
    key: &str,
    comment_id: &str,
) -> Result<(), JiraError> {
    let path = format!(
        "{}/issue/{}/comment/{}",
        connection.flavour.api(),
        encode_component(key),
        encode_component(comment_id)
    );
    http.json(connection, &Request::delete(path)).await?;
    Ok(())
}

pub async fn delete_issue(
    http: &Http,
    connection: &Connection,
    key: &str,
) -> Result<(), JiraError> {
    let path = format!(
        "{}/issue/{}?deleteSubtasks=true",
        connection.flavour.api(),
        encode_component(key)
    );
    http.json(connection, &Request::delete(path)).await?;
    Ok(())
}
