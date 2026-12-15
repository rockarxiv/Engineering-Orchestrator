//! `runModule` (`modules/runModule.ts`, KAN-105): one module run in `node moduleHost.mjs`, from the
//! outside, as the TypeScript launcher runs it — what goes on stdin, what is read back from each
//! descriptor, what is refused and in which words, and when the tree is killed.
//!
//! The host is the TypeScript's own (`moduleHost.mjs`, which stays: rust/CORE.md §0), started by
//! [`eo_process::spawn_with_pipes`] with the descriptors Node's
//! `stdio: ["pipe", "pipe", "pipe", "pipe", "pipe", "pipe", "pipe"]` gives it:
//!
//! - **stdin**: the request, one JSON object, then its end. It carries the result `nonce` and the
//!   `replyKey` the answers on fds 5 and 6 are signed with, so neither is in argv or the
//!   environment.
//! - **stdout, stderr**: the module's own output, into the transcript.
//! - **fd 3**: the transcript and the writes a module asks for, newline-delimited JSON: `output`,
//!   `exec`, `comment`, `attach`, `create` and `read` events.
//! - **fd 4**: the result, believed only on a line carrying the nonce.
//! - **fd 5**: the signed answer to a `ctx.createItem()`.
//! - **fd 6**: the signed answer to a read (`ctx.itemByKey()`, `ctx.runs()`, …), from
//!   [`ItemReads`].
//!
//! The runs this core makes have nowhere to post a comment, attach a file or create an item (an
//! intake check and an entry check have none in the TypeScript either: `createWatchCheck` and
//! `judge` wire no `onComment`, `onAttach` or `onCreate`), so every such event is refused, in the
//! transcript, with the TypeScript's sentence, after the checks the TypeScript makes first.
//!
//! The time limit and the kill grace are the core's timers ([`Timers`]), as the TypeScript's are
//! Node's: virtual in the harness, so a scenario's module runs on the clock its backend's would.

use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use super::module_host::{Finding, ModuleOutcome};
use super::rows::Module;
use crate::core::timers::Timers;

/// `DEFAULT_MODULE_TIMEOUT_MS` (`@eo/core`'s `limits.ts`).
pub const DEFAULT_MODULE_TIMEOUT_MS: f64 = 10.0 * 60.0 * 1000.0;

/// `KILL_GRACE_MS`.
pub(super) const KILL_GRACE_MS: u64 = 5000;

/// `MAX_RESULT_CHARS`, `MAX_PARTIAL_LINE_CHARS`.
const MAX_RESULT_CHARS: usize = 1_000_000;
const MAX_PARTIAL_LINE_CHARS: usize = 1_000_000;

/// `MAX_COMMENTS_PER_RUN`, `MAX_COMMENT_CHARS`.
pub const MAX_COMMENTS_PER_RUN: usize = 10;
pub const MAX_COMMENT_CHARS: usize = 4000;

/// `MAX_ATTACH_PATHS` (`MAX_ATTACHMENT_ADD_PATHS`).
pub const MAX_ATTACH_PATHS: usize = 8;

/// `MAX_CREATIONS_PER_RUN` (`MAX_MODULE_CREATIONS_PER_RUN`).
pub const MAX_CREATIONS_PER_RUN: usize = 10;

/// `MAX_OPTIONS`, `MAX_OPTION_CHARS`.
pub const MAX_OPTIONS: usize = 5;
pub const MAX_OPTION_CHARS: usize = 200;

/// `MODULE_CREATION_WAITS`.
const MODULE_CREATION_WAITS: [&str; 3] = ["none", "this_waits", "created_waits"];

/// `DEPENDENCY_WAITS`.
const DEPENDENCY_WAITS: [&str; 3] = ["finished", "reached", "none"];

/// `CREATION_DEPENDS_ON_REFUSAL`.
const CREATION_DEPENDS_ON_REFUSAL: &str = "dependsOn is a list of item keys, like [\"EO-40\"], or of { item, wait, step? }, like [{ item: \"EO-40\", wait: \"reached\", step: \"Review\" }].";

/// `launcher.items` absent: what every read is answered with.
const NO_READER: &str =
    "This build of EO gave the module host no way to read its database, so no ticket can be read.";

/// What a whole-item read resolves with: it may have to ask the backend.
pub type ItemRead<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + 'a>>;

/// What answers the host's reads on fd 6 (`ModuleItemReader`): each answer is the payload's
/// value, already in the shape the TypeScript sends it.
pub trait ItemReads {
    /// `{ item }`: the whole item, or null where no item has the key.
    fn read<'a>(&'a self, key: &'a str) -> ItemRead<'a>;
    /// `{ exists }`.
    fn exists(&self, key: &str) -> Result<bool, String>;
    /// `{ runs }`: null where no item has the key.
    fn runs(&self, key: &str) -> Result<Value, String>;
    /// `{ transitions }`: null where no item has the key.
    fn transitions(&self, key: &str) -> Result<Value, String>;
    /// `{ items: page }`, or `{ refused }`: the whole payload.
    fn items(&self, project: Option<&str>, filter: &Value) -> Result<Value, String>;
    /// `{ attachment }` (its bytes as base64), `{ attachment: null }` or `{ refused }`: the whole
    /// payload.
    fn attachment(&self, id: &str) -> Result<Value, String>;
}

/// What a write the host asks for resolves with.
pub type ModuleWrite = Pin<Box<dyn Future<Output = Result<Value, String>>>>;

/// Who writes what a module step's run asks for (`onComment`, `onAttach`, `onCreate`): the
/// supervisor's module steps (rust/W7D.md, S8). A run without one (an intake check, an entry
/// check) refuses each write with the TypeScript's sentence, as it has nowhere to make it.
pub trait ModuleWrites {
    /// `onComment({ key, body })`: `null` when posted, else the problem.
    fn comment(&self, key: String, body: String) -> ModuleWrite;
    /// `onAttach({ paths, caption, directory })`: `null` when attached, else the problem.
    fn attach(&self, paths: Value, caption: String, directory: String) -> ModuleWrite;
    /// `onCreate(creation, { atCap })`: `ModuleCreationAnswer`.
    fn create(&self, creation: Value, at_cap: bool) -> ModuleWrite;
}

/// `ModuleHostLauncher`: which Node runs which host, with what of its own environment, and what
/// answers its reads.
#[derive(Clone)]
pub struct Launcher {
    pub node: OsString,
    pub host_path: PathBuf,
    /// `hostEnv`: the host's environment before `SystemRoot` and `PATH` are added.
    pub host_env: Vec<(String, String)>,
    pub items: Option<Rc<dyn ItemReads>>,
}

/// `RunModuleRequest`, as far as this core's runs fill it.
pub struct RunRequest<'a> {
    pub module: &'a Module,
    /// The item's key; `None` on an intake check.
    pub item_key: Option<String>,
    /// `intake.job` on an intake check: `{ id, name }`.
    pub intake: Option<(String, String)>,
    /// The running item's project, for `ctx.items()` (on an intake check, the context's).
    pub project_id: Option<String>,
    pub cwd: PathBuf,
    /// The step's configured values, as stored (an object).
    pub inputs: Value,
    /// The module's environment, in the order it was resolved.
    pub env: Map<String, Value>,
    /// The names in `env` that are variables rather than secrets.
    pub variables: Vec<String>,
    pub timeout_ms: Option<f64>,
    /// `context`, `entry` and `entering`, as sent (null where absent).
    pub context: Value,
    pub entry: Value,
    pub entering: Value,
    /// `answer`: what `ctx.answer()` hands the module (EO-183); null where none.
    pub answer: Value,
    /// `signal`: cancelling the run kills the tree, as the time limit does.
    pub cancel: Option<crate::core::supervisor::side_call_slots::AbortSignal>,
    /// `onComment`, `onAttach` and `onCreate`, where the run has somewhere to write them.
    pub writes: Option<Rc<dyn ModuleWrites>>,
    /// The run's own systemd scope with its memory ceiling, where it has one (EO-738): a module
    /// step's run, whose host is started in it as an agent's tree is, so running out of memory
    /// stops the run and is said (`module_ran_out_of_memory`). None for a check and a test.
    pub scope: Option<eo_process::run_scope::RunProcessScope>,
}

/// `systemRootEnv(process.platform, process.env)`.
pub fn system_root_env() -> Option<(String, String)> {
    if eo_process::Platform::current() != eo_process::Platform::Win32 {
        return None;
    }
    std::env::var("SystemRoot")
        .ok()
        .filter(|root| !root.is_empty())
        .map(|root| ("SystemRoot".to_owned(), root))
}

/// The host's environment, as `runModule` builds it: `hostEnv`, then `SystemRoot` on Windows,
/// then the login shell's `PATH` as well as the inherited one (`searchPath()`, EO-655).
pub fn host_environment(host_env: &[(String, String)]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = Vec::new();
    let mut set = |name: &str, value: String| {
        env.retain(|(key, _)| key != name);
        env.push((name.to_owned(), value));
    };
    for (name, value) in host_env {
        set(name, value.clone());
    }
    if let Some((name, value)) = system_root_env() {
        set(&name, value);
    }
    set(
        "PATH",
        eo_process::search_path::search_path(&eo_process::search_path::SearchPathOptions::default()),
    );
    env
}

// ── Redaction ────────────────────────────────────────────────────────

/// UTF-16 units, as a JavaScript string is measured and cut.
fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn from_units(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// `text.split(value).join(replacement)`, on units.
fn replace_units(text: &[u16], value: &[u16], replacement: &[u16]) -> Vec<u16> {
    if value.is_empty() {
        return text.to_vec();
    }
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        if text[at..].starts_with(value) {
            out.extend_from_slice(replacement);
            at += value.len();
        } else {
            out.push(text[at]);
            at += 1;
        }
    }
    out
}

/// The secrets in the order `redactSecrets` applies them: non-empty, longest first (a stable
/// sort, so two of one length keep the environment's order).
fn secrets_in_order(env: &Map<String, Value>) -> Vec<(Vec<u16>, Vec<u16>)> {
    let mut entries: Vec<(Vec<u16>, Vec<u16>)> = env
        .iter()
        .filter_map(|(name, value)| {
            let value = value.as_str()?;
            (!value.is_empty()).then(|| (units(value), units(&format!("«{name}»"))))
        })
        .collect();
    entries.sort_by_key(|(value, _)| std::cmp::Reverse(value.len()));
    entries
}

fn redact_units(text: &[u16], secrets: &[(Vec<u16>, Vec<u16>)]) -> Vec<u16> {
    let mut out = text.to_vec();
    for (value, replacement) in secrets {
        out = replace_units(&out, value, replacement);
    }
    out
}

/// `redactSecrets(text, env)`: every secret value replaced with its name, longest first.
pub fn redact_secrets(text: &str, env: &Map<String, Value>) -> String {
    from_units(&redact_units(&units(text), &secrets_in_order(env)))
}

/// `redactDeep`: every string inside a value; keys are left.
fn redact_deep(value: &Value, env: &Map<String, Value>) -> Value {
    match value {
        Value::String(text) => Value::String(redact_secrets(text, env)),
        Value::Array(entries) => Value::Array(
            entries
                .iter()
                .map(|entry| redact_deep(entry, env))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, entry)| (key.clone(), redact_deep(entry, env)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `createRedactor(env)`: redaction across chunk boundaries.
struct Redactor {
    secrets: Vec<(Vec<u16>, Vec<u16>)>,
    values: Vec<Vec<u16>>,
    held: Vec<u16>,
}

impl Redactor {
    fn new(env: &Map<String, Value>) -> Self {
        let values = env
            .values()
            .filter_map(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(units)
            .collect();
        Self {
            secrets: secrets_in_order(env),
            values,
            held: Vec::new(),
        }
    }

    /// `partialTail`: the longest suffix that is a proper prefix of a secret.
    fn partial_tail(&self, text: &[u16]) -> usize {
        let mut longest = 0;
        for value in &self.values {
            let max = (value.len().saturating_sub(1)).min(text.len());
            let mut length = max;
            while length > longest {
                if text.ends_with(&value[..length]) {
                    longest = length;
                    break;
                }
                length -= 1;
            }
        }
        longest
    }

    fn push(&mut self, chunk: &str) -> String {
        let mut whole = std::mem::take(&mut self.held);
        whole.extend(chunk.encode_utf16());
        let redacted = redact_units(&whole, &self.secrets);
        let keep = redacted.len() - self.partial_tail(&redacted);
        self.held = redacted[keep..].to_vec();
        from_units(&redacted[..keep])
    }

    fn flush(&mut self) -> String {
        let rest = redact_units(&std::mem::take(&mut self.held), &self.secrets);
        from_units(&rest)
    }
}

// ── The request ──────────────────────────────────────────────────────

/// `resolveInputs(module, configured)`: the manifest's defaults, overlaid with the declared
/// names the step configured.
pub fn resolve_inputs(manifest: &Value, configured: &Value) -> Value {
    let mut inputs = Map::new();
    let declared = manifest["inputs"].as_object();
    if let Some(declared) = declared {
        for (name, input) in declared {
            match input.get("default") {
                None | Some(Value::Null) => {}
                Some(default) => {
                    inputs.insert(name.clone(), default.clone());
                }
            }
        }
    }
    if let Some(configured) = configured.as_object() {
        for (name, value) in configured {
            if declared.is_some_and(|declared| declared.contains_key(name)) {
                inputs.insert(name.clone(), value.clone());
            }
        }
    }
    Value::Object(inputs)
}

/// `moduleInputProblems(manifest, configured)`.
pub fn module_input_problems(manifest: &Value, configured: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(declared) = manifest["inputs"].as_object() else {
        return problems;
    };
    for (name, input) in declared {
        let value = configured.get(name).unwrap_or(&Value::Null);
        if value.is_null() {
            continue;
        }
        let kind = match value {
            Value::String(_) => Some("string"),
            Value::Number(_) => Some("number"),
            Value::Bool(_) => Some("boolean"),
            _ => None,
        };
        let expected = input["type"].as_str().unwrap_or_default();
        if kind == Some(expected) {
            continue;
        }
        let shown = match value {
            Value::String(text) => format!("the text {}", Value::String(text.clone())),
            Value::Number(number) => format!(
                "the number {}",
                crate::ported::js::number(number.as_f64().unwrap_or(f64::NAN))
            ),
            Value::Bool(flag) => format!("the boolean {flag}"),
            _ => "a value of none of those kinds".to_owned(),
        };
        problems.push(format!(
            "\"{name}\" expects a {expected}, and this step sets {shown}."
        ));
    }
    problems
}

/// A random version-4 UUID (`randomUUID()`), from the operating system's random bytes.
pub(super) fn random_uuid() -> Result<String, String> {
    let mut bytes = [0_u8; 16];
    eo_process::sys::random_bytes(&mut bytes).map_err(|error| error.to_string())?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(uuid::Uuid::from_bytes(bytes).hyphenated().to_string())
}

/// `randomBytes(32).toString("hex")`.
fn random_hex(count: usize) -> Result<String, String> {
    let mut bytes = vec![0_u8; count];
    eo_process::sys::random_bytes(&mut bytes).map_err(|error| error.to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// `createHmac("sha256", key).update(message).digest("hex")`.
pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    let mut mac =
        <Hmac<sha2::Sha256> as Mac>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(message);
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `JSON.stringify(value)` with every unit from U+007F up written `\uXXXX`, as `signedAnswer`
/// sends it: ASCII only.
pub fn ascii_json(value: &Value) -> String {
    let text = value.to_string();
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if u32::from(character) < 0x7f {
            out.push(character);
            continue;
        }
        let mut buffer = [0_u16; 2];
        for unit in character.encode_utf16(&mut buffer) {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    }
    out
}

/// `String(value)`, as a template literal writes it.
fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => {
            crate::ported::js::number(number.as_f64().unwrap_or(f64::NAN)).to_string()
        }
        Some(Value::Array(entries)) => entries
            .iter()
            .map(|entry| match entry {
                Value::Null => String::new(),
                other => js_string(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
    }
}

fn length16(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text.slice(-limit)`, by UTF-16 units.
pub(super) fn tail16(text: String, limit: usize) -> String {
    if text.len() <= limit {
        return text;
    }
    let all = units(&text);
    if all.len() <= limit {
        return text;
    }
    from_units(&all[all.len() - limit..])
}

// ── A creation held to its shape (`readCreation`) ───────────────────

const CREATION_FIELDS: [&str; 11] = [
    "idempotencyKey",
    "type",
    "title",
    "body",
    "spec",
    "pipeline",
    "parent",
    "repository",
    "existingBranch",
    "wait",
    "dependsOn",
];

/// `readCreation(raw)`: `Ok(())` where the creation has its shape, or the sentence saying what
/// is wrong with it.
fn creation_problem(raw: Option<&Value>) -> Option<String> {
    let Some(Value::Object(given)) = raw else {
        return Some("a creation is one object: { idempotencyKey, type, title, … }.".to_owned());
    };
    let unknown: Vec<String> = given
        .keys()
        .filter(|name| !CREATION_FIELDS.contains(&name.as_str()))
        .map(|name| Value::String(name.clone()).to_string())
        .collect();
    if !unknown.is_empty() {
        return Some(format!("a creation does not take {}.", unknown.join(", ")));
    }
    let text = |name: &str| {
        given
            .get(name)
            .and_then(Value::as_str)
            .map(crate::ported::js_trim)
            .filter(|text| !text.is_empty())
    };
    if text("idempotencyKey").is_none() {
        return Some("a creation needs an idempotencyKey, so that running this step twice does not create the item twice.".to_owned());
    }
    if text("type").is_none() {
        return Some("a creation names the type of item to create.".to_owned());
    }
    if text("title").is_none() {
        return Some("a creation needs a title.".to_owned());
    }
    if let Some(body) = given.get("body")
        && !body.is_null()
        && !body.is_string()
    {
        return Some("a body is text.".to_owned());
    }
    match given.get("spec") {
        None | Some(Value::Null | Value::Object(_)) => {}
        Some(_) => return Some("spec is an object of the fields the type declares.".to_owned()),
    }
    for name in ["pipeline", "parent", "repository"] {
        match given.get(name) {
            None | Some(Value::Null) => {}
            Some(Value::String(value)) if !crate::ported::js_trim(value).is_empty() => {}
            Some(_) => return Some(format!("{name} is a name, as text.")),
        }
    }
    if let Some(value) = given.get("existingBranch") {
        match value {
            Value::String(branch) if !crate::ported::js_trim(branch).is_empty() => {}
            _ => {
                return Some(
                    "existingBranch is the name of a branch that already exists, as text."
                        .to_owned(),
                );
            }
        }
    }
    if let Some(wait) = given.get("wait")
        && !wait
            .as_str()
            .is_some_and(|wait| MODULE_CREATION_WAITS.contains(&wait))
    {
        let waits: Vec<String> = MODULE_CREATION_WAITS
            .iter()
            .map(|wait| Value::String((*wait).to_owned()).to_string())
            .collect();
        return Some(format!("wait is one of {}.", waits.join(", ")));
    }
    match given.get("dependsOn") {
        None | Some(Value::Null) => {}
        Some(Value::Array(entries)) => {
            let fits = |entry: &Value| match entry {
                Value::String(key) => !key.is_empty() && !crate::ported::js_trim(key).is_empty(),
                Value::Object(gate) => {
                    gate.keys()
                        .all(|key| ["item", "wait", "step"].contains(&key.as_str()))
                        && gate
                            .get("item")
                            .and_then(Value::as_str)
                            .is_some_and(|item| {
                                !item.is_empty() && !crate::ported::js_trim(item).is_empty()
                            })
                        && gate
                            .get("wait")
                            .and_then(Value::as_str)
                            .is_some_and(|wait| DEPENDENCY_WAITS.contains(&wait))
                        && gate
                            .get("step")
                            .is_none_or(|step| step.as_str().is_some_and(|step| !step.is_empty()))
                }
                _ => false,
            };
            if !entries.iter().all(fits) {
                return Some(CREATION_DEPENDS_ON_REFUSAL.to_owned());
            }
        }
        Some(_) => return Some(CREATION_DEPENDS_ON_REFUSAL.to_owned()),
    }
    None
}

/// `readCreation(raw)`'s creation, for one [`creation_problem`] passed, with what a module chose
/// redacted (`redactSecrets`, `redactDeep`): trimmed names, `body` `""` where absent, `spec` `{}`,
/// and each `dependsOn` entry once.
fn redacted_creation(raw: Option<&Value>, secrets: &Map<String, Value>) -> Value {
    let given = raw.and_then(Value::as_object).cloned().unwrap_or_default();
    let trimmed = |name: &str| {
        given
            .get(name)
            .and_then(Value::as_str)
            .map(|text| crate::ported::js_trim(text).to_owned())
    };
    let mut creation = Map::new();
    let key = trimmed("idempotencyKey").unwrap_or_default();
    creation.insert(
        "idempotencyKey".into(),
        json!(redact_secrets(&key, secrets)),
    );
    creation.insert("type".into(), json!(trimmed("type").unwrap_or_default()));
    let title = trimmed("title").unwrap_or_default();
    creation.insert("title".into(), json!(redact_secrets(&title, secrets)));
    let body = given
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default();
    creation.insert("body".into(), json!(redact_secrets(body, secrets)));
    let spec = match given.get("spec") {
        Some(Value::Object(spec)) => Value::Object(spec.clone()),
        _ => json!({}),
    };
    creation.insert("spec".into(), redact_deep(&spec, secrets));
    for name in ["pipeline", "parent", "repository", "existingBranch"] {
        if let Some(value) = trimmed(name) {
            creation.insert(name.into(), json!(value));
        }
    }
    if let Some(wait) = given.get("wait") {
        creation.insert("wait".into(), wait.clone());
    }
    if let Some(Value::Array(entries)) = given.get("dependsOn") {
        let mut seen: Vec<String> = Vec::new();
        let mut depends = Vec::new();
        for entry in entries {
            let entry = match entry {
                Value::String(key) => json!(crate::ported::js_trim(key)),
                Value::Object(gate) => {
                    let mut gate = gate.clone();
                    if let Some(item) = gate.get("item").and_then(Value::as_str) {
                        let item = crate::ported::js_trim(item).to_owned();
                        gate.insert("item".into(), json!(item));
                    }
                    Value::Object(gate)
                }
                other => other.clone(),
            };
            let said = entry.to_string();
            if seen.contains(&said) {
                continue;
            }
            seen.push(said);
            depends.push(entry);
        }
        creation.insert("dependsOn".into(), Value::Array(depends));
    }
    Value::Object(creation)
}

// ── Findings (`watchFindingsProblem`, `WatchFindingSchema`) ──────────

const MAX_WATCH_FINDINGS: usize = 100;
const MAX_WATCH_FINDING_KEY_CHARS: usize = 200;

/// What zod 4 says of one field of a finding that is not what `WatchFindingSchema` takes.
fn finding_issue(entry: &Value) -> Option<(String, String)> {
    let Value::Object(fields) = entry else {
        return Some((
            String::new(),
            format!(
                "Invalid input: expected object, received {}",
                zod_type(entry)
            ),
        ));
    };
    let trimmed_text =
        |name: &str, required: bool, min: usize, max: Option<usize>| -> Option<String> {
            match fields.get(name) {
                None if !required => None,
                None => Some("Invalid input: expected string, received undefined".to_owned()),
                Some(Value::String(text)) => {
                    // zod counts code points.
                    let length = crate::ported::js_trim(text).chars().count();
                    if length < min {
                        return Some(format!(
                            "Too small: expected string to have >={min} characters"
                        ));
                    }
                    match max {
                        Some(max) if length > max => Some(format!(
                            "Too big: expected string to have <={max} characters"
                        )),
                        _ => None,
                    }
                }
                Some(other) => Some(format!(
                    "Invalid input: expected string, received {}",
                    zod_type(other)
                )),
            }
        };
    if let Some(problem) = trimmed_text("key", true, 1, Some(MAX_WATCH_FINDING_KEY_CHARS)) {
        return Some(("key".to_owned(), problem));
    }
    if let Some(problem) = trimmed_text("title", true, 1, None) {
        return Some(("title".to_owned(), problem));
    }
    match fields.get("body") {
        None | Some(Value::String(_)) => {}
        Some(other) => {
            return Some((
                "body".to_owned(),
                format!(
                    "Invalid input: expected string, received {}",
                    zod_type(other)
                ),
            ));
        }
    }
    match fields.get("spec") {
        None | Some(Value::Object(_)) => {}
        Some(other) => {
            return Some((
                "spec".to_owned(),
                format!(
                    "Invalid input: expected record, received {}",
                    zod_type(other)
                ),
            ));
        }
    }
    for name in ["existingBranch", "repository"] {
        if let Some(problem) = trimmed_text(name, false, 1, None) {
            return Some((name.to_owned(), problem));
        }
    }
    None
}

/// zod's name for what it received.
fn zod_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// `watchFindingsProblem(findings)`.
pub fn watch_findings_problem(findings: &[Value]) -> Option<String> {
    if findings.len() > MAX_WATCH_FINDINGS {
        return Some(format!(
            "An intake check may report at most {MAX_WATCH_FINDINGS} findings, and this one reported {}.",
            findings.len()
        ));
    }
    let mut seen: Vec<(String, usize)> = Vec::new();
    for (index, entry) in findings.iter().enumerate() {
        if let Some((path, message)) = finding_issue(entry) {
            let path = if path.is_empty() {
                String::new()
            } else {
                format!(" ({path})")
            };
            return Some(format!(
                "findings[{index}] is not a finding EO can file{path}: {message}."
            ));
        }
        let key = crate::ported::js_trim(entry["key"].as_str().unwrap_or_default()).to_owned();
        if let Some((_, before)) = seen.iter().find(|(seen, _)| *seen == key) {
            return Some(format!(
                "findings[{before}] and findings[{index}] both have the key \"{key}\". Each finding needs a key of its own."
            ));
        }
        seen.push((key, index));
    }
    None
}

/// `WatchFindingSchema.parse(finding)`: the trimmed strings, as zod's `.trim()` leaves them.
fn parse_finding(entry: &Value) -> Option<Finding> {
    let trimmed = |name: &str| {
        entry
            .get(name)
            .and_then(Value::as_str)
            .map(|text| crate::ported::js_trim(text).to_owned())
    };
    Some(Finding {
        key: trimmed("key")?,
        title: trimmed("title")?,
        body: entry.get("body").and_then(Value::as_str).map(str::to_owned),
        spec: entry.get("spec").filter(|spec| spec.is_object()).cloned(),
        existing_branch: trimmed("existingBranch"),
        repository: trimmed("repository"),
    })
}

// ── The run ──────────────────────────────────────────────────────────

pub(super) enum Heard {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    Transcript(Vec<u8>),
    Result(Vec<u8>),
    /// One of the six descriptors the parent reads reached its end.
    Ended,
    /// The process exited.
    Exited,
    /// Writing the request failed: `error.message`.
    Handoff(String),
    /// The run was cancelled (`signal`'s `abort`).
    Cancelled,
}

/// Reads one descriptor to its end, telling `heard` each chunk as `wrap` makes it.
pub(super) fn drain<R>(
    mut reader: R,
    heard: mpsc::UnboundedSender<Heard>,
    wrap: Option<fn(Vec<u8>) -> Heard>,
) where
    R: tokio::io::AsyncRead + Unpin + 'static,
{
    tokio::task::spawn_local(async move {
        let mut buffer = vec![0_u8; 65536];
        loop {
            match reader.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if let Some(wrap) = wrap {
                        let _ = heard.send(wrap(buffer[..count].to_vec()));
                    }
                }
            }
        }
        let _ = heard.send(Heard::Ended);
    });
}

/// What the run has said and done so far, as `runModule`'s closure holds it.
struct Run<'a> {
    request: &'a RunRequest<'a>,
    launcher: &'a Launcher,
    secrets: Map<String, Value>,
    redactor: Redactor,
    on_output: &'a mut dyn FnMut(&str),
    running_on: String,
    transcript: Vec<u8>,
    result: String,
    read_pipe: Option<tokio::io::WriteHalf<eo_process::Pipe>>,
    reply_pipe: Option<tokio::io::WriteHalf<eo_process::Pipe>>,
    reply_key: String,
    /// `commentsPosted`, attachments included.
    comments_posted: usize,
    /// `itemsCreated`.
    items_created: usize,
}

impl Run<'_> {
    fn emit(&mut self, text: &str) {
        let safe = self.redactor.push(text);
        if !safe.is_empty() {
            (self.on_output)(&safe);
        }
    }

    fn emit_rest(&mut self) {
        let rest = self.redactor.flush();
        if !rest.is_empty() {
            (self.on_output)(&rest);
        }
    }

    fn intake(&self) -> bool {
        self.request.intake.is_some()
    }

    /// `postComment`: the caps held here, then written by whoever wired `onComment`; refused, the
    /// run having nowhere to post one, where nobody did.
    async fn post_comment(&mut self, raw_key: Option<&Value>, raw_body: &str) {
        let given = raw_key
            .and_then(Value::as_str)
            .map(crate::ported::js_trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned);
        let Some(key) = given.or_else(|| self.request.item_key.clone()) else {
            self.emit("EO did not post a comment: an intake check has no item to comment on.\n");
            return;
        };
        let length = length16(raw_body);
        let problem = if length > MAX_COMMENT_CHARS {
            format!(
                "a comment may be at most {MAX_COMMENT_CHARS} characters and this one is {length}."
            )
        } else if self.comments_posted >= MAX_COMMENTS_PER_RUN {
            format!(
                "a module may post {MAX_COMMENTS_PER_RUN} comments in one run, and this run has posted them all."
            )
        } else if let Some(writes) = self.request.writes.clone() {
            let body = redact_secrets(raw_body, &self.secrets);
            match writes.comment(key.clone(), body).await {
                Ok(Value::String(problem)) => problem,
                Ok(_) => {
                    self.comments_posted += 1;
                    return;
                }
                Err(problem) => problem,
            }
        } else {
            "this run has nowhere to post one.".to_owned()
        };
        self.emit(&format!("EO did not post a comment on {key}: {problem}\n"));
    }

    /// `postAttachment`: refused, after the checks the TypeScript makes first.
    async fn post_attachment(&mut self, raw_paths: Option<&Value>, raw_caption: Option<&Value>) {
        let problem = (|| {
            if self.intake() {
                return "an intake check has no item to attach files to.".to_owned();
            }
            let paths = match raw_paths {
                Some(Value::Array(paths))
                    if !paths.is_empty()
                        && paths
                            .iter()
                            .all(|path| path.as_str().is_some_and(|path| !path.is_empty())) =>
                {
                    paths
                }
                _ => return "an attach names one or more file paths.".to_owned(),
            };
            if paths.len() > MAX_ATTACH_PATHS {
                return format!(
                    "one call may attach at most {MAX_ATTACH_PATHS} files and this one names {}.",
                    paths.len()
                );
            }
            let caption = match raw_caption {
                None | Some(Value::Null) => "",
                Some(Value::String(caption)) => caption.as_str(),
                Some(_) => return "a caption is text.".to_owned(),
            };
            let length = length16(caption);
            if length > MAX_COMMENT_CHARS {
                return format!(
                    "a caption may be at most {MAX_COMMENT_CHARS} characters and this one is {length}."
                );
            }
            if self.comments_posted >= MAX_COMMENTS_PER_RUN {
                return format!(
                    "a module may post {MAX_COMMENTS_PER_RUN} comments in one run, attachments included, and this run has posted them all."
                );
            }
            String::new()
        })();
        let problem = if !problem.is_empty() {
            problem
        } else if let Some(writes) = self.request.writes.clone() {
            let caption = match raw_caption {
                Some(Value::String(caption)) => redact_secrets(caption, &self.secrets),
                _ => String::new(),
            };
            let paths = raw_paths.cloned().unwrap_or(Value::Null);
            let directory = self.request.cwd.to_string_lossy().into_owned();
            match writes.attach(paths, caption, directory).await {
                Ok(Value::String(problem)) => problem,
                Ok(_) => {
                    self.comments_posted += 1;
                    return;
                }
                Err(problem) => problem,
            }
        } else {
            "this run has nowhere to attach them.".to_owned()
        };
        let running_on = self.running_on.clone();
        self.emit(&format!(
            "EO did not attach files to {running_on}: {problem}\n"
        ));
    }

    /// `postCreation`: refused in the transcript and answered on fd 5.
    async fn post_creation(&mut self, id: Option<&Value>, raw: Option<&Value>) {
        let problem = if self.intake() {
            "an intake check has no item to create items from. Return what it found as findings, and EO files each one on the job's pipeline.".to_owned()
        } else if self.request.module.manifest["needs"]["create"] != true {
            format!(
                "\"{}\" does not declare needs.create in its manifest, so it may not create items.",
                self.request.module.name
            )
        } else if let Some(problem) = creation_problem(raw) {
            problem
        } else if let Some(writes) = self.request.writes.clone() {
            let creation = redacted_creation(raw, &self.secrets);
            let answer = writes
                .create(creation, self.items_created >= MAX_CREATIONS_PER_RUN)
                .await
                .unwrap_or_else(|reason| json!({ "created": false, "reason": reason }));
            if answer["created"] == true {
                if answer["existing"] != true {
                    self.items_created += 1;
                }
                let line = self.signed(id, answer);
                if let (Some(line), Some(pipe)) = (line, self.reply_pipe.as_mut())
                    && pipe.write_all(line.as_bytes()).await.is_err()
                {
                    self.reply_pipe = None;
                }
                return;
            }
            js_string(answer.get("reason"))
        } else {
            "this run has nowhere to create one.".to_owned()
        };
        let running_on = self.running_on.clone();
        self.emit(&format!(
            "EO did not create an item from {running_on}: {problem}\n"
        ));
        let payload = json!({ "created": false, "reason": problem });
        let line = self.signed(id, payload);
        if let (Some(line), Some(pipe)) = (line, self.reply_pipe.as_mut())
            && pipe.write_all(line.as_bytes()).await.is_err()
        {
            self.reply_pipe = None;
        }
    }

    /// `signedAnswer`'s line, or `None` for an event that named no call.
    fn signed(&self, id: Option<&Value>, payload: Value) -> Option<String> {
        let id = id.and_then(Value::as_str).filter(|id| !id.is_empty())?;
        let signed = ascii_json(&json!({ "id": id, "payload": payload }));
        Some(format!(
            "{} {signed}\n",
            hmac_sha256_hex(self.reply_key.as_bytes(), signed.as_bytes())
        ))
    }

    /// `answerRead`: the read answered on fd 6.
    async fn answer_read(&mut self, id: Option<&Value>, event: &Map<String, Value>) {
        let key = event
            .get("key")
            .and_then(Value::as_str)
            .map(|key| crate::ported::js_trim(key).to_owned())
            .unwrap_or_default();
        let what = event.get("what").and_then(Value::as_str);
        let payload = match &self.launcher.items {
            None => json!({ "unavailable": NO_READER }),
            Some(items) => {
                let answered = match what {
                    Some("exists") => items
                        .exists(&key)
                        .map(|exists| json!({ "exists": !key.is_empty() && exists })),
                    Some("runs") => if key.is_empty() {
                        Ok(Value::Null)
                    } else {
                        items.runs(&key)
                    }
                    .map(|runs| json!({ "runs": runs })),
                    Some("transitions") => if key.is_empty() {
                        Ok(Value::Null)
                    } else {
                        items.transitions(&key)
                    }
                    .map(|transitions| json!({ "transitions": transitions })),
                    Some("items") => items.items(
                        self.request.project_id.as_deref(),
                        event.get("filter").unwrap_or(&Value::Null),
                    ),
                    Some("attachment") => {
                        if key.is_empty() {
                            Ok(json!({ "attachment": null }))
                        } else {
                            items.attachment(&key)
                        }
                    }
                    _ => if key.is_empty() {
                        Ok(Value::Null)
                    } else {
                        items.read(&key).await
                    }
                    .map(|item| json!({ "item": item })),
                };
                answered.unwrap_or_else(|error| {
                    json!({ "unavailable": format!("EO's ticket store could not be read: {error}") })
                })
            }
        };
        let line = self.signed(id, payload);
        if let (Some(line), Some(pipe)) = (line, self.read_pipe.as_mut())
            && pipe.write_all(line.as_bytes()).await.is_err()
        {
            self.read_pipe = None;
        }
    }

    /// The transcript's whole lines, each acted on in the order it arrived.
    async fn transcript(&mut self, chunk: &[u8]) {
        self.transcript.extend_from_slice(chunk);
        let Some(last) = self.transcript.iter().rposition(|byte| *byte == b'\n') else {
            self.bound_partial();
            return;
        };
        let rest = self.transcript.split_off(last + 1);
        let whole = std::mem::replace(&mut self.transcript, rest);
        self.bound_partial();
        let text = String::from_utf8_lossy(&whole).into_owned();
        for line in text.split('\n') {
            if crate::ported::js_trim(line).is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(line) {
                Ok(Value::Null) | Err(_) => self.emit(line),
                Ok(Value::Object(event)) => self.event(&event, line).await,
                Ok(_) => {}
            }
        }
    }

    fn bound_partial(&mut self) {
        if self.transcript.len() > MAX_PARTIAL_LINE_CHARS {
            let text = String::from_utf8_lossy(&self.transcript).into_owned();
            self.transcript = tail16(text, MAX_PARTIAL_LINE_CHARS).into_bytes();
        }
    }

    async fn event(&mut self, event: &Map<String, Value>, line: &str) {
        match event.get("type").and_then(Value::as_str) {
            Some("output") => {
                if let Some(text) = event.get("text").and_then(Value::as_str) {
                    let text = text.to_owned();
                    self.emit(&text);
                }
            }
            Some("exec") => {
                // `(event.args ?? []).join(" ")`: anything but a list throws, and the catch
                // writes the line as it came.
                let args = match event.get("args") {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::Array(args)) => args
                        .iter()
                        .map(|arg| match arg {
                            Value::Null => String::new(),
                            other => js_string(Some(other)),
                        })
                        .collect::<Vec<_>>()
                        .join(" "),
                    Some(_) => {
                        self.emit(line);
                        return;
                    }
                };
                let said = format!("$ {} {args}\n", js_string(event.get("bin")));
                self.emit(&said);
            }
            Some("comment") => {
                if let Some(body) = event.get("body").and_then(Value::as_str) {
                    let body = body.to_owned();
                    self.post_comment(event.get("key"), &body).await;
                }
            }
            Some("attach") => {
                self.post_attachment(event.get("paths"), event.get("caption"))
                    .await;
            }
            Some("create") => {
                self.post_creation(event.get("id"), event.get("creation"))
                    .await
            }
            Some("read") => self.answer_read(event.get("id"), event).await,
            _ => {}
        }
    }

    /// `signedOutcome`: the first line on fd 4 carrying the nonce.
    fn signed_outcome(&self, nonce: &str) -> Option<Value> {
        for line in self.result.split('\n') {
            if crate::ported::js_trim(line).is_empty() {
                continue;
            }
            if let Ok(Value::Object(framed)) = serde_json::from_str::<Value>(line)
                && framed.get("nonce").and_then(Value::as_str) == Some(nonce)
                && let Some(payload) = framed.get("payload")
            {
                return Some(payload.clone());
            }
        }
        None
    }

    /// `redactedOutcome(outcome)`.
    fn redacted(&self, payload: &Value) -> ModuleOutcome {
        let secrets = &self.secrets;
        if payload["ok"] != true {
            let reason = redact_secrets(&js_string(payload.get("reason")), secrets);
            let offered: Vec<String> = payload["options"]
                .as_array()
                .map(|options| {
                    options
                        .iter()
                        .map(|option| redact_secrets(&js_string(Some(option)), secrets))
                        .filter(|option| length16(option) <= MAX_OPTION_CHARS)
                        .collect()
                })
                .unwrap_or_default();
            return ModuleOutcome::Failed {
                reason,
                options: (!offered.is_empty()).then_some(offered),
                timed_out: payload["timedOut"] == true,
            };
        }
        let mut findings = None;
        if let Some(given) = payload.get("findings") {
            let Some(entries) = given.as_array().filter(|_| self.intake()) else {
                return ModuleOutcome::failed(
                    "This module returned findings, but findings are only read when the module runs as a pipeline's intake.",
                );
            };
            let redacted: Vec<Value> = entries
                .iter()
                .map(|entry| redact_deep(entry, secrets))
                .collect();
            if let Some(problem) = watch_findings_problem(&redacted) {
                return ModuleOutcome::failed(&redact_secrets(&problem, secrets));
            }
            findings = Some(redacted.iter().filter_map(parse_finding).collect());
        }
        let news = payload["news"].as_array().map(|news| {
            Value::Array(
                news.iter()
                    .map(|entry| {
                        json!({
                            "id": redact_secrets(&js_string(entry.get("id")), secrets),
                            "text": redact_secrets(&js_string(entry.get("text")), secrets),
                        })
                    })
                    .collect(),
            )
        });
        ModuleOutcome::Answered {
            result: js_string(payload.get("result")),
            detail: redact_secrets(&js_string(payload.get("detail")), secrets),
            findings,
            news,
            reason: payload["reason"]
                .as_str()
                .map(|reason| redact_secrets(reason, secrets)),
        }
    }
}

/// `spawn`'s `error.message` for a launch that failed: `spawn <file> <CODE>`.
pub(super) fn spawn_message(program: &OsString, error: &std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::Unsupported {
        return error.to_string();
    }
    format!(
        "spawn {} {}",
        program.to_string_lossy(),
        eo_process::sys::error_code(error)
    )
}

/// `runModule(launcher, request)`, with the transcript handed to `on_output` as it arrives,
/// redacted. Always answers: a module that throws, hangs or answers nonsense is an outcome.
pub async fn run_module(
    launcher: &Launcher,
    request: &RunRequest<'_>,
    timers: Arc<dyn Timers>,
    on_output: &mut dyn FnMut(&str),
) -> ModuleOutcome {
    let module = request.module;
    let timeout_ms = request.timeout_ms.unwrap_or(DEFAULT_MODULE_TIMEOUT_MS);
    let plain: Vec<&str> = request.variables.iter().map(String::as_str).collect();
    let secrets: Map<String, Value> = request
        .env
        .iter()
        .filter(|(name, _)| !plain.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let running_on = match (&request.intake, &request.item_key) {
        (None, Some(key)) => key.clone(),
        (Some((_, name)), _) => format!("the intake check for the job \"{name}\""),
        (None, None) => "the intake check for the job \"\"".to_owned(),
    };

    let wrong = module_input_problems(&module.manifest, &request.inputs);
    if !wrong.is_empty() {
        return ModuleOutcome::failed(&format!(
            "\"{}\" was not run: {} Ask the assistant to fix it on this step.",
            module.name,
            wrong.join(" ")
        ));
    }

    let (nonce, reply_key) = match (random_uuid(), random_hex(32)) {
        (Ok(nonce), Ok(key)) => (nonce, key),
        (Err(error), _) | (_, Err(error)) => {
            return ModuleOutcome::failed(&format!(
                "The module host could not be started: {error}"
            ));
        }
    };
    let mut host_env: Vec<(OsString, OsString)> = host_environment(&launcher.host_env)
        .into_iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    // What `systemd-run` reaches the user manager through, on a run with a scope (EO-738). The
    // module never sees them: the host empties its environment before importing it.
    if request.scope.is_some() {
        let ours: eo_process::Env = std::env::vars_os().collect();
        for (name, value) in eo_process::run_scope::bus_env(&ours) {
            host_env.retain(|(held, _)| held.as_os_str() != std::ffi::OsStr::new(&name));
            host_env.push((OsString::from(name), OsString::from(value)));
        }
    }
    let host_args = vec![launcher.host_path.clone().into_os_string()];
    // In the run's own systemd scope where the machine has one (EO-738), through the interface
    // every agent run's tree is started through; as it always was where not.
    let mut scoped = request.scope.as_ref().and_then(|scope| {
        let env: eo_process::Env = host_env.iter().cloned().collect();
        let name = format!("eo-tree-{}", random_uuid().unwrap_or_default());
        eo_process::run_scope::launch_in_run_scope(
            scope,
            &name,
            &launcher.node,
            &host_args,
            Some(&env),
            Some(request.cwd.as_path()),
        )
    });
    let (program, args) = match &scoped {
        Some(scoped) => (scoped.command.clone(), scoped.args.clone()),
        None => (launcher.node.clone(), host_args.clone()),
    };
    let spawned = eo_process::spawn_with_pipes(&eo_process::PipedCommand {
        program: &program,
        args: &args,
        env: &host_env,
        cwd: &request.cwd,
        extra: 4,
        detached: eo_process::Platform::current() != eo_process::Platform::Win32,
    });
    let mut run = Run {
        request,
        launcher,
        redactor: Redactor::new(&secrets),
        secrets,
        on_output,
        running_on,
        transcript: Vec::new(),
        result: String::new(),
        read_pipe: None,
        reply_pipe: None,
        reply_key: reply_key.clone(),
        comments_posted: 0,
        items_created: 0,
    };
    let mut spawned = match spawned {
        Ok(spawned) => spawned,
        Err(error) => {
            run.emit_rest();
            return ModuleOutcome::failed(&format!(
                "The module host could not be started: {}",
                spawn_message(&launcher.node, &error)
            ));
        }
    };
    let pid = spawned.child.id();
    if let Some(scoped) = scoped.as_mut() {
        let _ = scoped.adopt(pid);
    }

    let (heard, mut hearing) = mpsc::unbounded_channel();
    let mut extra = std::mem::take(&mut spawned.extra).into_iter();
    let (Some(fd3), Some(fd4), Some(fd5), Some(fd6)) =
        (extra.next(), extra.next(), extra.next(), extra.next())
    else {
        return ModuleOutcome::failed(
            "The module host could not be started: its descriptors were not made",
        );
    };
    drain(spawned.stdout, heard.clone(), Some(Heard::Stdout));
    drain(spawned.stderr, heard.clone(), Some(Heard::Stderr));
    drain(fd3, heard.clone(), Some(Heard::Transcript));
    drain(fd4, heard.clone(), Some(Heard::Result));
    let (fd5_read, fd5_write) = tokio::io::split(fd5);
    let (fd6_read, fd6_write) = tokio::io::split(fd6);
    drain(fd5_read, heard.clone(), None);
    drain(fd6_read, heard.clone(), None);
    run.reply_pipe = Some(fd5_write);
    run.read_pipe = Some(fd6_write);

    // The host as the root of a process tree of the core's (EO-494), so EO's quit ends it
    // whatever the run was doing (`end_all_process_trees`, the exit backstop), as the provider
    // host is ended; its own exit is heard through the tree's root.
    let root = eo_process::end_process::ChildProcess::new(spawned.child);
    let tree = eo_process::tree::ProcessTree::new(
        Arc::clone(&root) as Arc<dyn eo_process::end_process::EndableProcess>,
        &eo_process::tree::ProcessTree::new_marker(),
        eo_process::tree::ProcessTreeOptions {
            contain: eo_process::tree::ContainWith::Off,
            ..eo_process::tree::ProcessTreeOptions::default()
        },
    );
    let exited = heard.clone();
    let mut exit_watch = eo_process::end_process::EndableProcess::exit_watch(root.as_ref());
    tokio::task::spawn_local(async move {
        let _ = exit_watch.wait_for(|gone| *gone).await;
        let _ = exited.send(Heard::Exited);
    });
    if let Some(cancel) = &request.cancel {
        let cancelled = heard.clone();
        let send = move || {
            let _ = cancelled.send(Heard::Cancelled);
        };
        if cancel.aborted() {
            send();
        } else {
            cancel.on_abort(send);
        }
    }

    let stdin_request = json!({
        "nonce": nonce,
        "code": module.code,
        "needs": module.manifest["needs"],
        "watch": module.manifest["watch"] == true,
        "inputs": resolve_inputs(&module.manifest, &request.inputs),
        "itemKey": if request.intake.is_some() { Value::Null } else { request.item_key.clone().map_or(Value::Null, Value::String) },
        "intake": request.intake.as_ref().map_or(Value::Null, |(id, name)| json!({ "job": { "id": id, "name": name } })),
        "comments": { "maxPerRun": MAX_COMMENTS_PER_RUN, "maxChars": MAX_COMMENT_CHARS },
        "attachments": { "maxPaths": MAX_ATTACH_PATHS },
        "creations": { "maxPerRun": MAX_CREATIONS_PER_RUN },
        "replyKey": reply_key,
        "options": { "max": MAX_OPTIONS, "maxChars": MAX_OPTION_CHARS },
        "timeoutMs": crate::ported::js::number(timeout_ms),
        "answer": request.answer,
        "context": request.context,
        "entry": request.entry,
        "entering": request.entering,
        "entryCheck": module.manifest["entryCheck"] == true,
        "cwd": request.cwd.to_string_lossy(),
        "env": Value::Object(request.env.clone()),
    });
    let mut stdin = spawned.stdin;
    let handoff = heard.clone();
    tokio::task::spawn_local(async move {
        let text = stdin_request.to_string();
        let written = match stdin.write_all(text.as_bytes()).await {
            Ok(()) => stdin.shutdown().await,
            Err(error) => Err(error),
        };
        if let Err(error) = written {
            let message = format!("write {}", eo_process::sys::error_code(&error));
            let _ = handoff.send(Heard::Handoff(message));
        }
    });
    drop(heard);

    // `close`: the process gone and its six descriptors at their end.
    let mut ended = 0;
    let mut gone = false;
    let mut timed_out = false;
    let mut cancelled = false;
    let mut handoff_failure: Option<String> = None;
    let mut timeout = timers.sleep(timeout_ms.clamp(0.0, 9.0e15) as u64);
    let mut grace: crate::core::timers::Sleep = Box::pin(std::future::pending());
    let mut graced = false;
    loop {
        tokio::select! {
            heard = hearing.recv() => match heard {
                None => break,
                Some(Heard::Stdout(bytes) | Heard::Stderr(bytes)) => {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    run.emit(&text);
                }
                Some(Heard::Transcript(bytes)) => run.transcript(&bytes).await,
                Some(Heard::Result(bytes)) => {
                    let joined = std::mem::take(&mut run.result) + &String::from_utf8_lossy(&bytes);
                    run.result = tail16(joined, MAX_RESULT_CHARS);
                }
                Some(Heard::Ended) => ended += 1,
                Some(Heard::Exited) => gone = true,
                Some(Heard::Handoff(message)) => {
                    handoff_failure.get_or_insert(message);
                }
                // Cancellation kills the tree, as the time limit does; only who asked differs.
                Some(Heard::Cancelled) if !cancelled => {
                    cancelled = true;
                    if let Some(pid) = pid {
                        eo_process::kill_tree::kill_tree(pid);
                    }
                    grace = timers.sleep(KILL_GRACE_MS);
                    graced = true;
                }
                Some(Heard::Cancelled) => {}
            },
            () = &mut timeout, if !timed_out && !cancelled => {
                timed_out = true;
                if let Some(pid) = pid {
                    eo_process::kill_tree::kill_tree(pid);
                }
                grace = timers.sleep(KILL_GRACE_MS);
                graced = true;
            },
            () = &mut grace, if graced => break,
        }
        if gone && ended >= 6 {
            break;
        }
    }

    tree.dispose();
    let outcome = match run.signed_outcome(&nonce) {
        Some(payload) => run.redacted(&payload),
        None if cancelled => ModuleOutcome::failed("This module was cancelled."),
        None if timed_out => ModuleOutcome::Failed {
            reason: format!(
                "This module ran for longer than {} and was stopped. That is this step's time limit — ask the assistant to raise it on the step if the work genuinely takes longer.",
                core_limits_rs::port::describe_duration(timeout_ms).unwrap_or_default()
            ),
            options: None,
            timed_out: true,
        },
        None => {
            let reason = if let Some(failure) = &handoff_failure {
                format!(
                    "EO could not hand this module to its host, which exited before reading it: {failure}"
                )
            } else if crate::ported::js_trim(&run.result).is_empty() {
                "This module ended without returning a result. A promise it awaited may never have settled.".to_owned()
            } else {
                "This module produced no result EO could trust. Anything written to the result channel by the module itself is ignored.".to_owned()
            };
            // Redacted as every outcome is.
            ModuleOutcome::failed(&redact_secrets(&reason, &run.secrets))
        }
    };
    run.emit_rest();
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Map<String, Value> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), Value::String((*value).to_owned())))
            .collect()
    }

    #[test]
    fn secrets_are_redacted_longest_first_and_across_chunks() {
        let secrets = env(&[("SHORT", "abc"), ("LONG", "abcdef")]);
        assert_eq!(redact_secrets("x abcdef abc", &secrets), "x «LONG» «SHORT»");
        let secrets = env(&[("SHORT", "xyz"), ("LONG", "abcdef")]);
        let mut redactor = Redactor::new(&secrets);
        let mut out = redactor.push("token abcd");
        out.push_str(&redactor.push("ef end"));
        out.push_str(&redactor.flush());
        assert_eq!(out, "token «LONG» end");
        assert_eq!(redactor.push("plain"), "plain");
    }

    #[test]
    fn inputs_are_the_defaults_overlaid_with_what_was_declared() {
        let manifest = json!({ "inputs": { "a": { "type": "string", "default": "x" }, "b": { "type": "number" }, "c": { "type": "string", "default": null } } });
        let resolved = resolve_inputs(&manifest, &json!({ "b": 2, "z": 1, "a": "y" }));
        assert_eq!(resolved.to_string(), r#"{"a":"y","b":2}"#);
        assert_eq!(
            module_input_problems(&manifest, &json!({ "a": 3, "b": "eight" })),
            vec![
                "\"a\" expects a string, and this step sets the number 3.".to_owned(),
                "\"b\" expects a number, and this step sets the text \"eight\".".to_owned(),
            ]
        );
    }

    #[test]
    fn an_answer_is_ascii_and_signed_as_node_signs_it() {
        assert_eq!(
            ascii_json(&json!({ "id": "1", "payload": { "reason": "«A» é 😀" } })),
            format!(
                "{{\"id\":\"1\",\"payload\":{{\"reason\":\"{b}u00abA{b}u00bb {b}u00e9 {b}ud83d{b}ude00\"}}}}",
                b = '\\'
            )
        );
        // RFC 4231, test case 2.
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn findings_are_held_to_the_schema() {
        assert_eq!(
            watch_findings_problem(&[json!({ "key": " ", "title": "t" })]),
            Some("findings[0] is not a finding EO can file (key): Too small: expected string to have >=1 characters.".to_owned())
        );
        assert_eq!(
            watch_findings_problem(&[json!({ "key": "a", "title": "t" }), json!({ "key": " a", "title": "u" })]),
            Some("findings[0] and findings[1] both have the key \"a\". Each finding needs a key of its own.".to_owned())
        );
        assert_eq!(
            watch_findings_problem(&[json!({ "key": "a", "title": "t", "body": "b" })]),
            None
        );
    }

    #[test]
    fn a_creation_is_refused_for_its_first_problem() {
        assert_eq!(
            creation_problem(Some(
                &json!({ "idempotencyKey": "k", "type": "story", "title": "t", "colour": 1 })
            )),
            Some("a creation does not take \"colour\".".to_owned())
        );
        assert_eq!(
            creation_problem(Some(
                &json!({ "idempotencyKey": "k", "type": "story", "title": "t", "wait": "later" })
            )),
            Some("wait is one of \"none\", \"this_waits\", \"created_waits\".".to_owned())
        );
        assert_eq!(
            creation_problem(Some(
                &json!({ "idempotencyKey": "k", "type": "story", "title": "t" })
            )),
            None
        );
    }

    /// The real host, run by the backend's Node, as the harness's `mixed:jobs` runs it.
    mod host {
        use super::*;
        use crate::core::timers::TokioTimers;

        /// A store with one item, `EO-1`, whose whole view it cannot build.
        struct OneItem;

        impl ItemReads for OneItem {
            fn read<'a>(&'a self, _key: &'a str) -> ItemRead<'a> {
                Box::pin(std::future::ready(Err("no view here".into())))
            }
            fn exists(&self, key: &str) -> Result<bool, String> {
                Ok(key == "EO-1")
            }
            fn runs(&self, _key: &str) -> Result<Value, String> {
                Ok(json!([]))
            }
            fn transitions(&self, _key: &str) -> Result<Value, String> {
                Ok(json!([]))
            }
            fn items(&self, _project: Option<&str>, _filter: &Value) -> Result<Value, String> {
                Ok(json!({ "items": { "items": [], "total": 0, "nextOffset": null } }))
            }
            fn attachment(&self, _id: &str) -> Result<Value, String> {
                Ok(json!({ "attachment": null }))
            }
        }

        fn launcher() -> Option<Launcher> {
            let host_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../apps/desktop/src/main/modules/moduleHost.mjs");
            let found = std::process::Command::new("node")
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success());
            (found && host_path.exists()).then(|| Launcher {
                node: "node".into(),
                host_path,
                host_env: vec![("ELECTRON_RUN_AS_NODE".to_owned(), "1".to_owned())],
                items: Some(Rc::new(OneItem)),
            })
        }

        fn module(code: &str, manifest: Value) -> Module {
            Module {
                id: "m".into(),
                name: "Watcher".into(),
                archived: false,
                approved: true,
                manifest,
                code: code.into(),
            }
        }

        fn watch_manifest() -> Value {
            json!({ "name": "Watcher", "description": "", "inputs": {}, "needs": { "bin": [], "env": ["TOKEN"], "network": false, "item": false, "comment": false, "attach": false, "create": false }, "results": ["broken"], "watch": true })
        }

        async fn run(module: &Module, timeout_ms: Option<f64>) -> (ModuleOutcome, String) {
            let Some(launcher) = launcher() else {
                return (ModuleOutcome::failed("no node here"), String::new());
            };
            let cwd = std::env::temp_dir();
            let request = RunRequest {
                module,
                item_key: None,
                intake: Some(("job-1".into(), "Review queue".into())),
                project_id: None,
                cwd,
                inputs: json!({}),
                env: env(&[("TOKEN", "s3cret-value")]),
                variables: Vec::new(),
                timeout_ms,
                context: Value::Null,
                entry: Value::Null,
                entering: Value::Null,
                answer: Value::Null,
                cancel: None,
                writes: None,
                scope: None,
            };
            let mut output = String::new();
            let outcome = tokio::task::LocalSet::new()
                .run_until(run_module(
                    &launcher,
                    &request,
                    Arc::new(TokioTimers),
                    &mut |text| output.push_str(text),
                ))
                .await;
            (outcome, output)
        }

        #[tokio::test(flavor = "current_thread")]
        async fn an_intake_check_answers_with_findings_and_its_writes_are_refused() {
            if launcher().is_none() {
                return;
            }
            let code = r#"export default async function run(ctx) {
  ctx.log("token " + process.env.TOKEN);
  ctx.commentOn("EO-1", "hello");
  const read = ctx.itemByKey("EO-1");
  ctx.log("read " + read.found + " " + read.reason);
  return { ok: true, result: "waiting", detail: "Saw s3cret-value.", findings: [{ key: " pr-7 ", title: "Review #7", body: "b" }] };
}"#;
            let (outcome, output) = run(&module(code, watch_manifest()), None).await;
            assert_eq!(
                outcome,
                ModuleOutcome::Answered {
                    result: "waiting".into(),
                    detail: "Saw «TOKEN».".into(),
                    findings: Some(vec![Finding {
                        key: "pr-7".into(),
                        title: "Review #7".into(),
                        body: Some("b".into()),
                        spec: None,
                        existing_branch: None,
                        repository: None,
                    }]),
                    // The host says what changed since EO last looked, on every `waiting`.
                    news: Some(json!([])),
                    reason: None,
                }
            );
            assert!(output.contains("token «TOKEN»\n"), "{output}");
            assert!(!output.contains("s3cret"), "{output}");
            assert!(
                output.contains(
                    "EO did not post a comment on EO-1: this run has nowhere to post one.\n"
                ),
                "{output}"
            );
            assert!(
                output.contains("read false EO's ticket store could not be read: no view here"),
                "{output}"
            );
        }

        #[tokio::test(flavor = "current_thread")]
        async fn a_module_that_runs_too_long_is_killed_and_said_to_have_been() {
            if launcher().is_none() {
                return;
            }
            let code = "export default async function run() { await new Promise(() => setInterval(() => {}, 1000)); }";
            let started = std::time::Instant::now();
            let (outcome, _) = run(&module(code, watch_manifest()), Some(1500.0)).await;
            assert!(started.elapsed() < std::time::Duration::from_secs(8));
            assert_eq!(
                outcome,
                ModuleOutcome::Failed {
                    reason: format!(
                        "This module ran for longer than {} and was stopped. That is this step's time limit — ask the assistant to raise it on the step if the work genuinely takes longer.",
                        core_limits_rs::port::describe_duration(1500.0).unwrap_or_default()
                    ),
                    options: None,
                    timed_out: true,
                }
            );
        }

        #[tokio::test(flavor = "current_thread")]
        async fn a_failure_is_redacted_and_a_module_without_a_result_is_said_to_be() {
            if launcher().is_none() {
                return;
            }
            let (outcome, _) = run(
                &module("export default async function run() { return { ok: false, reason: 'bad s3cret-value' }; }", watch_manifest()),
                None,
            )
            .await;
            assert_eq!(outcome, ModuleOutcome::failed("bad «TOKEN»"));
            let (outcome, _) = run(
                &module(
                    "export default async function run() { process.exit(0); }",
                    watch_manifest(),
                ),
                None,
            )
            .await;
            assert_eq!(
                outcome,
                ModuleOutcome::failed(
                    "This module ended without returning a result. A promise it awaited may never have settled."
                )
            );
        }
    }
}
