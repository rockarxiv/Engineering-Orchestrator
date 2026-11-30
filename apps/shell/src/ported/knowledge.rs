//! The pure reads of one route group, answered in Rust from the backend's database
//! (`src/ported/PORTING.md`). The candidates: Configuration and what EO knows: `guards:get`, `memory:list`, `memory:search`, `memory:get`, `assist:list`, `gallery:list`, `suggestions:detail`, `registry:get`, `repositoryIntelligence:getConfig`.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; a candidate that
//! turns out to write, or to need what only the backend holds, stays with the backend.
//!
//! Ported:
//!
//! - `guards:get` — `readGuards` (`ipc/configCommands.ts`): the saved `engine.guards` object
//!   merged over `DEFAULT_GUARD_CONFIG`, less the retired keys, then held to `GuardConfigSchema`.
//! - `memory:list` — `listMemoryCommand` (`ipc/memoryCommands.ts`): `listMemories`
//!   (`db/repos/memoriesRepo.ts`) with each entry's `memoryUsageByEntry`
//!   (`db/repos/memoryUseRepo.ts`).
//! - `memory:search` — `searchMemories` (`db/repos/memorySearchRepo.ts`), with the approximate
//!   search of `db/approximateSearch.ts`: the query's words' trigrams asked of `memories_fts`,
//!   ranked by its `bm25`, and kept where some word is mostly in the folded body.
//!
//! A stored value outside the response schema (a guardrail out of range, a retirement reason or
//! scope kind this build has no word for, a time stored as text) makes `handleIpcRequest` throw
//! after the handler, and these answer as the backend the recordings come from does:
//! `String(error)`, which for that error is the deterministic
//! `Error: Handler for "<channel>" returned a response that fails its own schema`. (A packaged
//! backend says `Internal error` there instead.)
//!
//! Left with the backend:
//!
//! - `memory:get` — the consolidations that wrote or retired the entry come from
//!   `record.memoryConsolidations`, which for a project moved to an organisation asks that
//!   organisation's server (`record/deviceRecord.ts`, `record/remoteRecord.ts`): the network.
//! - `assist:list` — every chat's `state` turns on `approvableIds`, which asks of each proposal
//!   comment whether its run's stored result parses against `AssistOutputSchema` (cards, drafts
//!   holding whole pipeline documents, preprocessed) and the work-proposal schemas. Those have no
//!   Rust port, and a partial check would call a chat `waiting` where the backend says `idle`.
//! - `gallery:list` — fetches the gallery's index over the network, keeps what it listed in
//!   memory (`rememberListed`), asks the organisation's server for its people, and asks each
//!   installed backend's CLI whether it is signed in (`signedInBackends`).
//! - `suggestions:detail` — its needs come from `signedInBackends`, which may spawn each
//!   backend's CLI, and from the module secrets the backend holds.
//! - `registry:get` — the roles, builtins and packs are the registry the backend built from its
//!   packs at start (`registry.ts`), which is not in the database.
//! - `repositoryIntelligence:getConfig` — each index's `workspacePath` is joined onto the backend
//!   process's home directory (`os.homedir()`, `~/.eo/worktrees/<KEY>`) with that platform's
//!   separator, which is not in the database either.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::store::{Store, fold_case};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 3] = ["guards:get", "memory:list", "memory:search"];

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let guards = Arc::clone(&store);
    let list = Arc::clone(&store);
    router
        .with("guards:get", move |request: Request| -> Answer {
            answer(&request, super::check_void, |()| read_guards(&guards))
        })
        .with("memory:list", move |request: Request| -> Answer {
            answer(&request, check_list, |payload| {
                list_memories(&list, &payload)
            })
        })
        .with("memory:search", move |request: Request| -> Answer {
            answer(&request, check_search, |payload| {
                search_memories(&store, &payload)
            })
        })
}

/// A read's answer: `Some` the response, `None` a response that fails its own schema.
type Read = Result<Option<Value>, String>;

/// `handleIpcRequest` (`ipc/handleRequest.ts`): the payload checked, the handler run, its answer
/// held to the response schema.
fn answer<P>(
    request: &Request,
    check: impl FnOnce(Option<&Value>) -> Result<P, Vec<String>>,
    read: impl FnOnce(P) -> Read,
) -> Answer {
    let channel = &request.channel;
    super::ready(match check(request.payload.as_ref()) {
        Err(issues) => super::refused(channel, issues),
        Ok(payload) => match read(payload) {
            Ok(Some(data)) => super::ok(data),
            Ok(None) => json!({
                "ok": false,
                "error": {
                    "message": format!(
                        "Error: Handler for \"{channel}\" returned a response that fails its own schema"
                    ),
                },
            }),
            Err(error) => {
                eprintln!("[eo-shell] {channel} could not be read: {error}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        },
    })
}

// ── Numbers as JavaScript has them ─────────────────────────────────

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// A JavaScript number as `JSON.stringify` writes it, read back as serde_json reads that text:
/// an integral value as an integer (`-0` as `0`), anything else as a float.
fn js_number(number: f64) -> Value {
    if number.is_finite() && number.fract() == 0.0 && number.abs() < 1e21 {
        if number.abs() < 9.2e18 {
            // Integral and in range, so the conversion is exact.
            return json!(number as i64);
        }
        if number > 0.0 && number < 1.8e19 {
            return json!(number as u64);
        }
    }
    serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number)
}

/// A column's value as better-sqlite3 hands it to JavaScript.
fn js(value: &Sql) -> Value {
    match value {
        Sql::Null => Value::Null,
        Sql::Integer(integer) => {
            if integer.unsigned_abs() <= 1 << 53 {
                json!(integer)
            } else {
                js_number(*integer as f64)
            }
        }
        Sql::Real(real) => js_number(*real),
        Sql::Text(text) => Value::String(text.clone()),
        // A Buffer: neither a string nor a number to any schema here.
        Sql::Blob(bytes) => Value::Array(bytes.iter().map(|byte| json!(byte)).collect()),
    }
}

/// `typeof value === "number"` and finite, as `z.number()` takes it.
fn number_of(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

/// `z.number().int()`'s integer: whole, and within the safe range.
fn int_of(value: &Value) -> Option<f64> {
    number_of(value).filter(|number| number.fract() == 0.0 && number.abs() <= MAX_SAFE)
}

// ── guards:get ─────────────────────────────────────────────────────

const GUARDS_KEY: &str = "engine.guards";
/// `RETIRED_GUARD_KEYS`: ignored when read.
const RETIRED_GUARD_KEYS: [&str; 2] = ["memoryScopeMaxEntries", "memoryScopeMaxChars"];

/// What `GuardConfigSchema` asks of one field.
enum Rule {
    /// `z.number().int()` from `min` to `max`, and `.nullable()` where `nullable`.
    Int {
        min: f64,
        max: Option<f64>,
        nullable: bool,
    },
    Bool,
}

const fn int(min: f64, max: f64) -> Rule {
    Rule::Int {
        min,
        max: Some(max),
        nullable: false,
    }
}

const fn int_from(min: f64, nullable: bool) -> Rule {
    Rule::Int {
        min,
        max: None,
        nullable,
    }
}

/// `GuardConfigSchema`'s fields, each with `DEFAULT_GUARD_CONFIG`'s value as JSON.
fn guard_fields() -> [(&'static str, Rule, Value); 20] {
    [
        ("globalConcurrency", int(1.0, 16.0), json!(1)),
        ("perRepositoryConcurrency", int(1.0, 16.0), json!(1)),
        ("perAgentConcurrency", int(1.0, 16.0), json!(1)),
        ("perItemAttemptLimit", int(1.0, 20.0), json!(3)),
        ("wallClockTimeoutMs", int_from(1.0, false), json!(7_200_000)),
        ("inactivityTimeoutMs", int_from(0.0, false), json!(600_000)),
        ("perItemBudgetCents", int_from(0.0, true), Value::Null),
        ("dailyBudgetCents", int_from(0.0, true), json!(5_000)),
        ("interpretReplies", Rule::Bool, json!(true)),
        ("agentMentionDepth", int(1.0, 20.0), json!(3)),
        ("watchRoundTripsPerItem", int(1.0, 100.0), json!(5)),
        ("memoryDeliveryChars", int(1.0, 40_000.0), json!(4_000)),
        ("skillStaleAfterRuns", int(1.0, 10_000.0), json!(20)),
        ("skillArchiveAfterRuns", int(1.0, 10_000.0), json!(50)),
        ("skillMaxBodyChars", int(1.0, 1_000_000.0), json!(8_000)),
        ("trialsFirst", Rule::Bool, json!(true)),
        ("trialRoundsPerDraft", int(1.0, 100.0), json!(8)),
        ("trialBudgetCentsPerDraft", int_from(0.0, true), Value::Null),
        ("trialStopOnRepeatedFailure", Rule::Bool, json!(true)),
        (
            "runMemoryMaxMb",
            Rule::Int {
                min: 256.0,
                max: Some(1_048_576.0),
                nullable: true,
            },
            Value::Null,
        ),
    ]
}

/// The value as the schema passes it on, or `None` where it fails.
fn held_to(rule: &Rule, value: &Value) -> Option<Value> {
    match rule {
        Rule::Bool => value.as_bool().map(Value::Bool),
        Rule::Int { nullable: true, .. } if value.is_null() => Some(Value::Null),
        Rule::Int { min, max, .. } => int_of(value)
            .filter(|number| number >= min && max.is_none_or(|max| *number <= max))
            .map(js_number),
    }
}

/// `readGuards`: `{ ...DEFAULT_GUARD_CONFIG, ...saved }`. Spreading anything but an object adds
/// no key the schema keeps (a string's or an array's indices are dropped by it).
fn read_guards(store: &Store) -> Read {
    let saved = match store.setting(GUARDS_KEY)? {
        Some(Value::Object(saved)) => saved,
        _ => Map::new(),
    };
    let mut guards = Map::new();
    for (name, rule, default) in guard_fields() {
        let value = match saved.get(name) {
            Some(value) if !RETIRED_GUARD_KEYS.contains(&name) => value,
            _ => &default,
        };
        let Some(value) = held_to(&rule, value) else {
            return Ok(None);
        };
        guards.insert(name.to_owned(), value);
    }
    Ok(Some(Value::Object(guards)))
}

// ── The contract's checks, in zod's words ──────────────────────────

const SCOPE_KINDS: [&str; 3] = ["project", "workspace", "container"];
const SOURCE_KINDS: [&str; 2] = ["person", "run"];
const ENTRY_STATES: [&str; 3] = ["active", "retired", "consolidated"];
const RETIREMENT_REASONS: [&str; 5] = [
    "edited",
    "retired",
    "consolidated",
    "moved_to_skill",
    "superseded",
];
/// `MAX_MEMORY_SEARCH_QUERY_CHARS`.
const MAX_QUERY_CHARS: usize = 500;
/// `MEMORY_SEARCH_MIN_WORD_CHARS`.
const MIN_WORD_CHARS: usize = 3;
const QUERY_HAS_NO_WORD: &str = "query needs at least one word of 3 or more letters or digits; for a shorter one, use where with contains on body.";

fn expected(what: &str, value: Option<&Value>) -> String {
    format!(
        "Invalid input: expected {what}, received {}",
        super::received(value)
    )
}

/// The payload as an object, or zod's one issue for anything else.
fn object(payload: Option<&Value>) -> Result<&Map<String, Value>, Vec<String>> {
    match payload {
        Some(Value::Object(object)) => Ok(object),
        _ => Err(vec![expected("object", payload)]),
    }
}

/// `z.enum(options)`.
fn one_of(
    value: Option<&Value>,
    options: &'static [&'static str],
    issues: &mut Vec<String>,
) -> Option<&'static str> {
    let found = value
        .and_then(Value::as_str)
        .and_then(|text| options.iter().position(|option| *option == text));
    if found.is_none() {
        let listed: Vec<String> = options
            .iter()
            .map(|option| format!("\"{option}\""))
            .collect();
        issues.push(format!(
            "Invalid option: expected one of {}",
            listed.join("|")
        ));
    }
    found.map(|index| options[index])
}

/// `String.prototype.trim`'s white space: ECMAScript's WhiteSpace and LineTerminator.
fn is_js_space(character: char) -> bool {
    matches!(
        character,
        '\u{9}'..='\u{d}'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// `.length`, in UTF-16 code units.
fn js_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `z.string()`, `.trim()` where `trim`, then `.min(1)` where `nonempty`.
fn string(
    value: Option<&Value>,
    trim: bool,
    nonempty: bool,
    issues: &mut Vec<String>,
) -> Option<String> {
    let Some(Value::String(text)) = value else {
        issues.push(expected("string", value));
        return None;
    };
    let text = if trim { js_trim(text) } else { text.as_str() };
    if nonempty && text.is_empty() {
        issues.push("Too small: expected string to have >=1 characters".into());
        return None;
    }
    Some(text.to_owned())
}

fn boolean(value: Option<&Value>, issues: &mut Vec<String>) -> Option<bool> {
    let flag = value.and_then(Value::as_bool);
    if flag.is_none() {
        issues.push(expected("boolean", value));
    }
    flag
}

/// `z.string().min(1)`.
fn id(value: Option<&Value>, issues: &mut Vec<String>) -> Option<String> {
    string(value, false, true, issues)
}

/// `z.number().int().nonnegative()`.
fn count(value: Option<&Value>, issues: &mut Vec<String>) -> Option<i64> {
    let Some(number) = value.and_then(Value::as_f64) else {
        issues.push(expected("number", value));
        return None;
    };
    if number.fract() != 0.0 || !number.is_finite() {
        issues.push("Invalid input: expected int, received number".into());
        return None;
    }
    let before = issues.len();
    if number > MAX_SAFE {
        issues.push(format!("Too big: expected int to be <={MAX_SAFE}"));
    }
    if number < -MAX_SAFE {
        issues.push(format!("Too small: expected int to be >=-{MAX_SAFE}"));
    }
    if number < 0.0 {
        issues.push("Too small: expected number to be >=0".into());
    }
    // Whole and within the safe range, so the conversion is exact.
    (issues.len() == before).then_some(number as i64)
}

/// An optional field: absent passes, anything else is held to `check`.
fn optional<T>(
    object: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
    check: impl FnOnce(Option<&Value>, &mut Vec<String>) -> Option<T>,
) -> Option<T> {
    object.get(key).and_then(|value| check(Some(value), issues))
}

// ── memory:list ────────────────────────────────────────────────────

struct ListRequest {
    kind: &'static str,
    id: String,
    include_retired: bool,
}

/// `MemoryListRequestSchema`.
fn check_list(payload: Option<&Value>) -> Result<ListRequest, Vec<String>> {
    let object = object(payload)?;
    let mut issues = Vec::new();
    let scope = match object.get("scope") {
        Some(Value::Object(scope)) => {
            let kind = one_of(scope.get("kind"), &SCOPE_KINDS, &mut issues);
            let id = string(scope.get("id"), false, true, &mut issues);
            kind.zip(id)
        }
        other => {
            issues.push(expected("object", other));
            None
        }
    };
    let include_retired = optional(object, "includeRetired", &mut issues, boolean);
    match scope {
        Some((kind, id)) if issues.is_empty() => Ok(ListRequest {
            kind,
            id,
            include_retired: include_retired.unwrap_or(false),
        }),
        _ => Err(issues),
    }
}

/// The columns `toView` reads, in this order.
const ENTRY_COLUMNS: &str = "m.id, m.scope_kind, m.scope_id, m.body, m.source_kind, m.source_person_id, m.source_run_id, m.source_item_id, m.created_at, m.updated_at, m.retired_at, m.retired_reason, m.consolidation_id, m.extracted, m.contradicts_repository_file";

/// One `memories` row, as `ENTRY_COLUMNS` reads it.
struct Entry {
    id: Value,
    scope_kind: Value,
    scope_id: Value,
    body: Value,
    run_source: bool,
    person_id: Value,
    run_id: Value,
    item_id: Value,
    created_at: Value,
    updated_at: Value,
    retired_at: Value,
    retired_reason: Value,
    consolidation_id: Value,
    extracted: Value,
    contradicts: Value,
}

impl Entry {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let value = |index: usize| row.get::<_, Sql>(index).map(|value| js(&value));
        Ok(Self {
            id: value(0)?,
            scope_kind: value(1)?,
            scope_id: value(2)?,
            body: value(3)?,
            run_source: value(4)? == "run",
            person_id: value(5)?,
            run_id: value(6)?,
            item_id: value(7)?,
            created_at: value(8)?,
            updated_at: value(9)?,
            retired_at: value(10)?,
            retired_reason: value(11)?,
            consolidation_id: value(12)?,
            extracted: flag(&row.get::<_, Sql>(13)?),
            contradicts: flag(&row.get::<_, Sql>(14)?),
        })
    }

    /// The fields `MemoryEntryViewSchema` and `MemorySearchEntrySchema` share.
    fn common(&self, usage: &Usage) -> Map<String, Value> {
        let (deliveries, uses) = self
            .id
            .as_str()
            .and_then(|id| usage.get(id))
            .copied()
            .unwrap_or((0, 0));
        let mut entry = Map::new();
        entry.insert("id".into(), self.id.clone());
        entry.insert("body".into(), self.body.clone());
        entry.insert("createdAt".into(), self.created_at.clone());
        entry.insert("updatedAt".into(), self.updated_at.clone());
        entry.insert("retiredAt".into(), self.retired_at.clone());
        entry.insert("retiredReason".into(), self.retired_reason.clone());
        entry.insert("consolidationId".into(), self.consolidation_id.clone());
        entry.insert("contradictsRepositoryFile".into(), self.contradicts.clone());
        entry.insert("deliveries".into(), json!(deliveries));
        entry.insert("uses".into(), json!(uses));
        entry
    }

    /// `toView` with its usage, or `None` where `MemoryListEntrySchema` refuses it.
    fn view(&self, usage: &Usage) -> Option<Value> {
        let source = if self.run_source {
            let mut source = json!({ "type": "run", "runId": self.run_id, "itemId": self.item_id });
            if self.extracted == true {
                source["extracted"] = Value::Bool(true);
            }
            source
        } else {
            json!({ "type": "person", "personId": self.person_id })
        };
        let mut entry = self.common(usage);
        entry.insert(
            "scope".into(),
            json!({ "kind": self.scope_kind, "id": self.scope_id }),
        );
        entry.insert("source".into(), source);
        (self.holds_common() && scope_holds(&self.scope_kind, &self.scope_id))
            .then_some(Value::Object(entry))
    }

    /// What both schemas ask of the shared fields, and of the person's or run's ids.
    fn holds_common(&self) -> bool {
        self.id.is_string()
            && self.body.is_string()
            && number_of(&self.created_at).is_some()
            && number_of(&self.updated_at).is_some()
            && (self.retired_at.is_null() || number_of(&self.retired_at).is_some())
            && (self.retired_reason.is_null()
                || self
                    .retired_reason
                    .as_str()
                    .is_some_and(|reason| RETIREMENT_REASONS.contains(&reason)))
            && string_or_null(&self.consolidation_id)
            && self.contradicts.is_boolean()
            && if self.run_source {
                string_or_null(&self.run_id) && string_or_null(&self.item_id)
            } else {
                string_or_null(&self.person_id)
            }
    }
}

/// `MemoryScopeSchema`.
fn scope_holds(kind: &Value, id: &Value) -> bool {
    kind.as_str()
        .is_some_and(|kind| SCOPE_KINDS.contains(&kind))
        && id.as_str().is_some_and(|id| !id.is_empty())
}

fn string_or_null(value: &Value) -> bool {
    value.is_null() || value.is_string()
}

/// Drizzle's boolean column: `Number(value) === 1`.
fn flag(value: &Sql) -> Value {
    match value {
        Sql::Null => Value::Null,
        Sql::Integer(integer) => Value::Bool(*integer == 1),
        Sql::Real(real) => Value::Bool(*real == 1.0),
        Sql::Text(text) => Value::Bool(js_trim(text).parse::<f64>().is_ok_and(|n| n == 1.0)),
        Sql::Blob(_) => Value::Bool(false),
    }
}

/// How many runs were given each entry, and how many said they used it, by id.
type Usage = HashMap<String, (i64, i64)>;

/// `memoryUsageByEntry`: `memoryUsageQuery` for each kind of event. An id that is not a string
/// is a key no entry's id can find.
fn memory_usage(connection: &rusqlite::Connection) -> rusqlite::Result<Usage> {
    let mut usage = Usage::new();
    for (index, kind) in ["memory_delivered", "memory_used"].into_iter().enumerate() {
        let mut statement = connection.prepare_cached(&format!(
            "with events as materialized (
               select run_id, payload from run_events where type = '{kind}'
             )
             select given.value as \"id\", count(distinct e.run_id) as \"runs\"
             from events e
             join json_each(e.payload, '$.entryIds') given
             group by given.value"
        ))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if let Sql::Text(id) = row.get::<_, Sql>(0)? {
                let runs: i64 = row.get(1)?;
                let counted = usage.entry(id).or_insert((0, 0));
                if index == 0 {
                    counted.0 = runs;
                } else {
                    counted.1 = runs;
                }
            }
        }
    }
    Ok(usage)
}

/// `listMemoryCommand`: the scope's active entries newest first, then, asked for, its retired
/// ones most recently retired first.
fn list_memories(store: &Store, request: &ListRequest) -> Read {
    let (entries, usage) = store.read(|connection| {
        let usage = memory_usage(connection)?;
        let mut entries = Vec::new();
        let orders: &[&str] = if request.include_retired {
            &[
                "m.retired_at IS NULL ORDER BY m.created_at DESC, m.id DESC",
                "m.retired_at IS NOT NULL ORDER BY m.retired_at DESC, m.id DESC",
            ]
        } else {
            &["m.retired_at IS NULL ORDER BY m.created_at DESC, m.id DESC"]
        };
        for order in orders {
            let mut statement = connection.prepare_cached(&format!(
                "SELECT {ENTRY_COLUMNS} FROM memories m WHERE m.scope_kind = ?1 AND m.scope_id = ?2 AND {order}"
            ))?;
            let rows = statement.query_map([request.kind, request.id.as_str()], Entry::read)?;
            for row in rows {
                entries.push(row?);
            }
        }
        Ok((entries, usage))
    })?;
    Ok(entries
        .iter()
        .map(|entry| entry.view(&usage))
        .collect::<Option<Vec<_>>>()
        .map(|entries| json!({ "entries": entries })))
}

// ── memory:search ──────────────────────────────────────────────────

#[derive(Default)]
struct SearchRequest {
    query: Option<String>,
    scope_kind: Option<&'static str>,
    scope_id: Option<String>,
    scope_name: Option<String>,
    project_id: Option<String>,
    source_kind: Option<&'static str>,
    run_id: Option<String>,
    item_id: Option<String>,
    extracted: Option<bool>,
    state: Option<&'static str>,
    contradicts: Option<bool>,
    created_since: Option<i64>,
    created_until: Option<i64>,
    updated_since: Option<i64>,
    updated_until: Option<i64>,
}

/// `MemorySearchRequestSchema`, field by field in its order.
fn check_search(payload: Option<&Value>) -> Result<SearchRequest, Vec<String>> {
    let object = object(payload)?;
    let mut issues = Vec::new();
    let query = optional(object, "query", &mut issues, |value, issues| {
        let Some(Value::String(text)) = value else {
            issues.push(expected("string", value));
            return None;
        };
        let text = js_trim(text);
        let before = issues.len();
        if text.is_empty() {
            issues.push("Too small: expected string to have >=1 characters".into());
        }
        if js_length(text) > MAX_QUERY_CHARS {
            issues.push(format!(
                "Too big: expected string to have <={MAX_QUERY_CHARS} characters"
            ));
        }
        if search_words(text).is_empty() {
            issues.push(QUERY_HAS_NO_WORD.into());
        }
        (issues.len() == before).then(|| text.to_owned())
    });
    let request = SearchRequest {
        query,
        scope_kind: optional(object, "scopeKind", &mut issues, |value, issues| {
            one_of(value, &SCOPE_KINDS, issues)
        }),
        scope_id: optional(object, "scopeId", &mut issues, id),
        scope_name: optional(object, "scopeName", &mut issues, |value, issues| {
            string(value, true, true, issues)
        }),
        project_id: optional(object, "projectId", &mut issues, id),
        source_kind: optional(object, "sourceKind", &mut issues, |value, issues| {
            one_of(value, &SOURCE_KINDS, issues)
        }),
        run_id: optional(object, "runId", &mut issues, id),
        item_id: optional(object, "itemId", &mut issues, id),
        extracted: optional(object, "extracted", &mut issues, boolean),
        state: optional(object, "state", &mut issues, |value, issues| {
            one_of(value, &ENTRY_STATES, issues)
        }),
        contradicts: optional(object, "contradictsRepositoryFile", &mut issues, boolean),
        created_since: optional(object, "createdSince", &mut issues, count),
        created_until: optional(object, "createdUntil", &mut issues, count),
        updated_since: optional(object, "updatedSince", &mut issues, count),
        updated_until: optional(object, "updatedUntil", &mut issues, count),
    };
    if issues.is_empty() {
        Ok(request)
    } else {
        Err(issues)
    }
}

/// `memorySearchWords`: runs of letters and digits in the folded query, each once, of at least
/// three characters.
fn search_words(query: &str) -> Vec<String> {
    let folded = fold_case(query);
    let mut words: Vec<String> = Vec::new();
    for word in folded.split(|character: char| !is_letter_or_digit(character)) {
        if word.chars().count() >= MIN_WORD_CHARS && !words.iter().any(|seen| seen == word) {
            words.push(word.to_owned());
        }
    }
    words
}

/// `[\p{L}\p{N}]`. `is_alphabetic` is `\p{L}` and the letter numbers, plus the marks and the
/// enclosed letters Unicode calls Other_Alphabetic, which are taken back out.
fn is_letter_or_digit(character: char) -> bool {
    character.is_numeric()
        || (character.is_alphabetic()
            && !unicode_normalization::char::is_combining_mark(character)
            && !matches!(
                u32::from(character),
                0x24B6..=0x24E9 | 0x1F130..=0x1F149 | 0x1F150..=0x1F169 | 0x1F170..=0x1F189
            ))
}

/// `trigramsOf`: every three-character piece, by code point.
fn trigrams_of(text: &str) -> Vec<String> {
    let characters: Vec<char> = text.chars().collect();
    characters
        .windows(3)
        .map(|piece| piece.iter().collect())
        .collect()
}

/// `prepareQuery`: each word's distinct trigrams, and the MATCH expression of all of them.
struct Prepared {
    words: Vec<Vec<String>>,
    matching: String,
}

fn prepare_query(query: &str) -> Prepared {
    let distinct = |pieces: Vec<String>| {
        let mut kept: Vec<String> = Vec::new();
        for piece in pieces {
            if !kept.contains(&piece) {
                kept.push(piece);
            }
        }
        kept
    };
    let words: Vec<Vec<String>> = search_words(query)
        .iter()
        .map(|word| distinct(trigrams_of(word)))
        .collect();
    let all = distinct(words.iter().flatten().cloned().collect());
    let quoted: Vec<String> = all
        .iter()
        .map(|piece| format!("\"{}\"", piece.replace('"', "\"\"")))
        .collect();
    Prepared {
        words,
        matching: quoted.join(" OR "),
    }
}

/// `bodyMatches`: some word with at least half its trigrams in the folded body.
fn body_matches(prepared: &Prepared, body: &str) -> bool {
    let held: HashSet<String> = trigrams_of(&fold_case(body)).into_iter().collect();
    prepared.words.iter().any(|trigrams| {
        let found = trigrams
            .iter()
            .filter(|piece| held.contains(*piece))
            .count();
        // Counts of a query's trigrams: far below where f64 loses precision.
        let share = found as f64 / trigrams.len() as f64;
        !trigrams.is_empty() && share >= 0.5
    })
}

/// `entryProjectId`.
const ENTRY_PROJECT_ID: &str = "CASE WHEN m.scope_kind = 'project' THEN m.scope_id WHEN w.id IS NOT NULL THEN w.project_id ELSE m.project_id END";

/// One row of `selectEntries`.
struct Selected {
    entry: Entry,
    project_name: Value,
    project_id: Value,
    item_key: Value,
    container_key: Value,
    container_title: Value,
    replaces_id: Value,
    superseded_ids: Value,
}

impl Selected {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let value = |index: usize| row.get::<_, Sql>(index).map(|value| js(&value));
        Ok(Self {
            entry: Entry::read(row)?,
            project_name: value(15)?,
            project_id: value(16)?,
            item_key: value(17)?,
            container_key: value(18)?,
            container_title: value(19)?,
            replaces_id: value(20)?,
            superseded_ids: match row.get::<_, Sql>(21)? {
                // Drizzle's json column: `JSON.parse` of the text.
                Sql::Text(text) => serde_json::from_str(&text).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        21,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?,
                other => js(&other),
            },
        })
    }

    /// `scopeName`.
    fn scope_name(&self, names: &HashMap<String, String>) -> Value {
        match self.entry.scope_kind.as_str() {
            Some("project") => self.project_name.clone(),
            Some("container") => match (&self.container_key, &self.container_title) {
                (Value::Null, _) | (_, Value::Null) => Value::Null,
                (key, title) => Value::String(format!("{} {}", template(key), template(title))),
            },
            _ => self
                .entry
                .scope_id
                .as_str()
                .and_then(|id| names.get(id))
                .map_or(Value::Null, |name| Value::String(name.clone())),
        }
    }

    /// `toEntry`, or `None` where `MemorySearchEntrySchema` refuses it.
    fn entry(&self, names: &HashMap<String, String>, usage: &Usage) -> Option<Map<String, Value>> {
        let entry = &self.entry;
        let source = if entry.run_source {
            json!({ "type": "run", "runId": entry.run_id, "itemId": entry.item_id, "itemKey": self.item_key })
        } else {
            json!({ "type": "person", "personId": entry.person_id })
        };
        let state = if entry.retired_at.is_null() {
            "active"
        } else if entry.retired_reason == "consolidated" {
            "consolidated"
        } else {
            "retired"
        };
        let name = self.scope_name(names);
        let mut view = entry.common(usage);
        view.insert(
            "scope".into(),
            json!({ "kind": entry.scope_kind, "id": entry.scope_id, "name": name }),
        );
        view.insert("projectId".into(), self.project_id.clone());
        view.insert("source".into(), source);
        view.insert("extracted".into(), entry.extracted.clone());
        view.insert("state".into(), json!(state));
        view.insert("replacesId".into(), self.replaces_id.clone());
        view.insert("supersededIds".into(), self.superseded_ids.clone());
        let holds = entry.holds_common()
            && scope_holds(&entry.scope_kind, &entry.scope_id)
            && string_or_null(&name)
            && string_or_null(&self.project_id)
            && entry.extracted.is_boolean()
            && string_or_null(&self.replaces_id)
            && self
                .superseded_ids
                .as_array()
                .is_some_and(|ids| ids.iter().all(Value::is_string))
            && (!entry.run_source || string_or_null(&self.item_key));
        holds.then_some(view)
    }
}

/// A value in a template literal. Only text reaches one from these columns.
fn template(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// `workspaceNames`: `workspaceLabel` of every workspace, by id. A git or folder workspace's
/// config is parsed by its kind's schema, and one that fails it fails the read, as it throws in
/// `toDomain`.
fn workspace_names(store: &Store) -> Result<HashMap<String, String>, String> {
    let rows: Vec<(Sql, Sql, Sql)> = store.read(|connection| {
        let mut statement = connection
            .prepare_cached("SELECT id, kind, config FROM workspaces ORDER BY created_at ASC")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect()
    })?;
    let mut names = HashMap::new();
    for (id, kind, config) in rows {
        let (Sql::Text(id), Sql::Text(kind)) = (id, kind) else {
            return Err("a workspace without a text id or kind".into());
        };
        let config: Value = match config {
            Sql::Text(text) => {
                serde_json::from_str(&text).map_err(|error| format!("workspace {id}: {error}"))?
            }
            other => js(&other),
        };
        let label = match kind.as_str() {
            "git-worktree" => git_name(&config),
            "folder" => folder_path(&config),
            _ => Some(kind.clone()),
        }
        .ok_or_else(|| format!("workspace {id}: its config fails its kind's schema"))?;
        names.insert(id, label);
    }
    Ok(names)
}

/// `GitWorkspaceConfigSchema.parse(config).name`.
fn git_name(config: &Value) -> Option<String> {
    let config = config.as_object()?;
    let absent_or = |key: &str, holds: &dyn Fn(&Value) -> bool| config.get(key).is_none_or(holds);
    let text_or_null = |value: &Value| string_or_null(value);
    let holds = config.get("repoPath").is_some_and(Value::is_string)
        && absent_or("description", &text_or_null)
        && absent_or("baseBranch", &Value::is_string)
        && absent_or("testCommand", &text_or_null)
        && absent_or("lintCommand", &text_or_null)
        && absent_or("buildCommand", &text_or_null)
        && absent_or("checkTimeoutMinutes", &|value| {
            int_of(value).is_some_and(|minutes| (1.0..=120.0).contains(&minutes))
        })
        && absent_or("forgeOpenPr", &Value::is_boolean)
        && absent_or("forgeKind", &|value| {
            value.is_null() || value == "github" || value == "gitlab"
        })
        && absent_or("forgeRemote", &Value::is_string)
        && absent_or("forgeDraft", &Value::is_boolean)
        && absent_or("forgeTemplatePath", &text_or_null)
        && absent_or("forgeReviewers", &|value| {
            value
                .as_array()
                .is_some_and(|reviewers| reviewers.iter().all(Value::is_string))
        });
    config
        .get("name")
        .and_then(Value::as_str)
        .filter(|_| holds)
        .map(str::to_owned)
}

/// `FolderWorkspaceConfigSchema.parse(config).path`.
fn folder_path(config: &Value) -> Option<String> {
    let config = config.as_object()?;
    if !config.get("perItemSubfolder").is_none_or(Value::is_boolean) {
        return None;
    }
    config
        .get("path")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// A `WHERE` being built: its clauses, and the values bound to their `?`s.
#[derive(Default)]
struct Filter {
    clauses: Vec<String>,
    parameters: Vec<Sql>,
}

impl Filter {
    /// Adds `clause`, its `?` bound to `value`.
    fn bind(&mut self, clause: &str, value: Sql) {
        self.parameters.push(value);
        let mark = format!("?{}", self.parameters.len());
        self.clauses.push(clause.replace('?', &mark));
    }

    /// `column IN (…)` over `values`.
    fn within(&mut self, column: &str, values: Vec<Sql>) -> String {
        let marks: Vec<String> = values
            .into_iter()
            .map(|value| {
                self.parameters.push(value);
                format!("?{}", self.parameters.len())
            })
            .collect();
        format!("{column} IN ({})", marks.join(", "))
    }
}

/// `scopesNamed`: the projects called `name`, and the workspaces shown under it, ignoring case in
/// every script, as a clause; `false` where there are none.
fn scopes_named(
    connection: &rusqlite::Connection,
    name: &str,
    names: &HashMap<String, String>,
    filter: &mut Filter,
) -> rusqlite::Result<bool> {
    let wanted = fold_case(js_trim(name));
    let mut statement = connection.prepare_cached("SELECT id, name FROM projects")?;
    let projects =
        statement.query_map([], |row| Ok((row.get::<_, Sql>(0)?, row.get::<_, Sql>(1)?)))?;
    let mut project_ids = Vec::new();
    for project in projects {
        let (id, project_name) = project?;
        if let Sql::Text(project_name) = project_name
            && fold_case(&project_name) == wanted
        {
            project_ids.push(id);
        }
    }
    let workspace_ids: Vec<Sql> = names
        .iter()
        .filter(|(_, label)| fold_case(label) == wanted)
        .map(|(id, _)| Sql::Text(id.clone()))
        .collect();
    let mut clauses = Vec::new();
    for (kind, ids) in [("project", project_ids), ("workspace", workspace_ids)] {
        if !ids.is_empty() {
            let within = filter.within("m.scope_id", ids);
            clauses.push(format!("(m.scope_kind = '{kind}' AND {within})"));
        }
    }
    if clauses.is_empty() {
        return Ok(false);
    }
    filter.clauses.push(format!("({})", clauses.join(" OR ")));
    Ok(true)
}

/// The filters a search request gives, as `searchMemories` writes them, after the scope name.
fn filters(request: &SearchRequest, filter: &mut Filter) {
    let text = |value: &str| Sql::Text(value.to_owned());
    if let Some(id) = &request.project_id {
        filter.bind(&format!("({ENTRY_PROJECT_ID}) = ?"), text(id));
    }
    if let Some(kind) = request.source_kind {
        filter.bind("m.source_kind = ?", text(kind));
    }
    if let Some(id) = &request.run_id {
        filter.bind("m.source_run_id = ?", text(id));
    }
    if let Some(id) = &request.item_id {
        filter.bind("m.source_item_id = ?", text(id));
    }
    // A boolean column is bound as drizzle writes it: 1 or 0.
    if let Some(extracted) = request.extracted {
        filter.bind("m.extracted = ?", Sql::Integer(i64::from(extracted)));
    }
    match request.state {
        Some("active") => filter.clauses.push("m.retired_at IS NULL".into()),
        Some("consolidated") => filter
            .clauses
            .push("(m.retired_at IS NOT NULL AND m.retired_reason = 'consolidated')".into()),
        Some(_) => filter.clauses.push(
            "(m.retired_at IS NOT NULL AND (m.retired_reason IS NULL OR m.retired_reason <> 'consolidated'))"
                .into(),
        ),
        None => {}
    }
    if let Some(contradicts) = request.contradicts {
        filter.bind(
            "m.contradicts_repository_file = ?",
            Sql::Integer(i64::from(contradicts)),
        );
    }
    for (comparison, moment) in [
        ("m.created_at >= ?", request.created_since),
        ("m.created_at < ?", request.created_until),
        ("m.updated_at >= ?", request.updated_since),
        ("m.updated_at < ?", request.updated_until),
    ] {
        if let Some(moment) = moment {
            filter.bind(comparison, Sql::Integer(moment));
        }
    }
}

/// What a search found: the rows, and with a query, each id's bm25.
type Found = (Vec<Selected>, Option<HashMap<String, f64>>);

/// `searchMemories`' statements: `None` where a scope name names nothing, or a query has no
/// word to match on.
fn find(
    connection: &rusqlite::Connection,
    request: &SearchRequest,
    names: &HashMap<String, String>,
    prepared: Option<&Prepared>,
) -> rusqlite::Result<Option<Found>> {
    let mut filter = Filter::default();
    if let Some(kind) = request.scope_kind {
        filter.bind("m.scope_kind = ?", Sql::Text(kind.to_owned()));
    }
    if let Some(id) = &request.scope_id {
        filter.bind("m.scope_id = ?", Sql::Text(id.clone()));
    }
    if let Some(name) = &request.scope_name
        && !scopes_named(connection, name, names, &mut filter)?
    {
        return Ok(None);
    }
    filters(request, &mut filter);
    // A query with no word long enough matches nothing rather than everything.
    if prepared.is_some_and(|prepared| prepared.matching.is_empty()) {
        return Ok(None);
    }
    if let Some(prepared) = prepared {
        filter.bind(
            "m.id IN (SELECT id FROM memories_fts WHERE memories_fts MATCH ?)",
            Sql::Text(prepared.matching.clone()),
        );
    }
    let condition = if filter.clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", filter.clauses.join(" AND "))
    };
    let mut statement = connection.prepare(&format!(
        "SELECT {ENTRY_COLUMNS}, p.name, {ENTRY_PROJECT_ID}, i.key, ci.key, ci.title, m.replaces_id, m.superseded_ids
         FROM memories m
         LEFT JOIN projects p ON m.scope_kind = 'project' AND p.id = m.scope_id
         LEFT JOIN workspaces w ON m.scope_kind = 'workspace' AND w.id = m.scope_id
         LEFT JOIN items ci ON m.scope_kind = 'container' AND ci.id = m.scope_id
         LEFT JOIN items i ON i.id = m.source_item_id
         {condition}
         ORDER BY m.created_at DESC, m.id DESC"
    ))?;
    let rows = statement
        .query_map(
            rusqlite::params_from_iter(filter.parameters),
            Selected::read,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let Some(prepared) = prepared else {
        return Ok(Some((rows, None)));
    };
    let mut statement = connection.prepare_cached(
        "select id, bm25(memories_fts) as rank from memories_fts where memories_fts match ?1",
    )?;
    let hits = statement.query_map([&prepared.matching], |row| {
        Ok((row.get::<_, Sql>(0)?, row.get::<_, f64>(1)?))
    })?;
    let mut ranks = HashMap::new();
    for hit in hits {
        if let (Sql::Text(id), rank) = hit? {
            ranks.insert(id, rank);
        }
    }
    Ok(Some((rows, Some(ranks))))
}

/// `searchMemories`: entries matching every filter, newest first, or best match first with a
/// query, each with its score.
fn search_memories(store: &Store, request: &SearchRequest) -> Read {
    let names = workspace_names(store)?;
    let usage = store.read(memory_usage)?;
    let prepared = request.query.as_deref().map(prepare_query);
    let Some((rows, ranks)) =
        store.read(|connection| find(connection, request, &names, prepared.as_ref()))?
    else {
        return Ok(Some(json!({ "entries": [] })));
    };
    let (Some(prepared), Some(ranks)) = (&prepared, ranks) else {
        return Ok(rows
            .iter()
            .map(|row| row.entry(&names, &usage).map(Value::Object))
            .collect::<Option<Vec<_>>>()
            .map(|entries| json!({ "entries": entries })));
    };
    let mut matched = Vec::new();
    for row in &rows {
        let Some(body) = row.entry.body.as_str() else {
            return Err("an entry's body is not text".into());
        };
        if body_matches(prepared, body) {
            let rank = row
                .entry
                .id
                .as_str()
                .and_then(|id| ranks.get(id))
                .copied()
                .unwrap_or(0.0);
            matched.push((row, rank, matched.len()));
        }
    }
    // Stable on the newest-first order the query read them in.
    matched.sort_by(|a, b| {
        a.1.partial_cmp(&b.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.2.cmp(&b.2))
    });
    let mut entries = Vec::new();
    for (row, rank, _) in matched {
        let Some(mut entry) = row.entry(&names, &usage) else {
            return Ok(None);
        };
        // bm25 is lower for a better match; the score is it negated.
        entry.insert("score".into(), js_number(-rank));
        entries.push(Value::Object(entry));
    }
    Ok(Some(json!({ "entries": entries })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_json_stringify_writes_them() {
        assert_eq!(js_number(-0.0), json!(0));
        assert_eq!(js_number(3.0), json!(3));
        assert_eq!(js_number(1.5), json!(1.5));
        assert_eq!(js_number(1e300), json!(1e300));
    }

    #[test]
    fn query_words_are_letters_and_digits_folded() {
        assert_eq!(
            search_words("Re-run the WINDOWS  ab"),
            ["run", "the", "windows"]
        );
        assert_eq!(search_words("STRAßE straße"), ["strasse"]);
        assert!(search_words("a b").is_empty());
    }

    #[test]
    fn trim_is_javascripts() {
        assert_eq!(js_trim("\u{feff} x \u{3000}"), "x");
        assert_eq!(js_trim("\u{85}"), "\u{85}");
    }
}
