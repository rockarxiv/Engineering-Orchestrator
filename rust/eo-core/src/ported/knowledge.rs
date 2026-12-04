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
//! - `registry:get` — `withActionUses(db, toRegistryView(registryForProject(db, activeProjectId)))`
//!   (`ipc/handlers.ts`, `registry.ts`, `ipc/roleActionCommands.ts`): the packs' roles, builtins,
//!   vocabulary and entry rule kinds from the registry the backend installed at start
//!   (`super::registry`, held to it by `ported-registry.json`); the active project's item types
//!   (`itemTypesFor`: spec shapes and overrides through their schemas, a refused one read as
//!   none); the roles' own definitions (`definedActions`: a row with no results, an action EO runs
//!   for itself and a pack's own role on its own action left out); the settings people saved
//!   (`actionSettingsOf`); and each action's `usedBy` (`actionUses`: live pipelines' agent steps
//!   by their agent's kind, and every older version unfinished work is still on,
//!   `olderVersionsInUse`). Recorded in `ported-knowledge-registry.json` ([`REGISTRY_CHANNELS`]).
//!   The TypeScript compiles each definition with ajv and drops one that does not compile
//!   (`compiledSchemaFor`); where a definition's fields go beyond the plain keywords this can
//!   vouch for (a `pattern`, a `format`, a `$schema`, `oneOf`, a repeated `required` name), the
//!   request is handed back to the backend (`Router::with_partial`).
//!
//! - `assist:list` — `listAssist` (`ipc/assistCommands.ts`), recorded on its own in
//!   `ported-knowledge-assist.json` ([`ASSIST_CHANNELS`]): the chats of the active project as
//!   `listAssistThreads` (`roles/assist.ts`) lists them — the open ones newest-started first and
//!   then in the person's stored order (`assist.openOrder`), the put-away ones the person spoke in
//!   by last activity (`lastSpokeAmong`: the newest comment, the item's start, the room's
//!   `resumedAt`), none on an archived project, each titled by its opening (`threadOpening`) and
//!   marked shown as `shownAssistConversation` decides (`assist.shownConversationId`, by project
//!   or stored before projects) — and each chat's `state` (`chatState`): working while a run is
//!   queued or running on it, waiting while a question (`answerableQuestionIds`) or a card or
//!   proposal (`approvableIds`, with the assistant room's `assistCardView` and
//!   `proposalSummaryOf`) is the person's to answer. Those last turn on whether a run's stored
//!   result parses (`parsedResultOf`, which throws on a result that is a string, a number or a
//!   boolean): how many cards `AssistOutputSchema` reads off it, and whether
//!   `DiscussionOutputSchema` has a work proposal in the comment's slot. [`assist_results`]
//!   judges both. A result with cards parses exactly when its message is one, every card is
//!   one (`AssistCardSchema`, each kind ported with its refinements) and nothing that is a card
//!   of its own comes beside them; a result with no cards has none whatever it holds. A slot's
//!   proposal is there exactly when the result's message is one, it asks no question, and every
//!   proposal is one (`DiscussionProposalSchema`, ported whole). Both are held to the verdicts
//!   the schemas give a corpus of results, valid and mutated at every place
//!   (`ported-knowledge-assist-corpus.json`). The one shape not judged — a lone
//!   `pipelineKeepMine` card beside drafts, which parses only if every draft does — hands the
//!   request back (`Router::with_partial`) when a chat's state turns on it; so does a title the
//!   80-unit cut splits inside a character, which the answer here cannot carry. `summariseProposal`
//!   reads items and types to word a proposal's rows, which throws only on a row whose JSON does
//!   not parse; those reads are not repeated here, so such a database is answered rather than
//!   failed.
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
//! - `gallery:list` — fetches the gallery's index over the network, keeps what it listed in
//!   memory (`rememberListed`), asks the organisation's server for its people, and asks each
//!   installed backend's CLI whether it is signed in (`signedInBackends`).
//! - `suggestions:detail` — its needs come from `signedInBackends`, which may spawn each
//!   backend's CLI, and from the module secrets the backend holds.
//! - `repositoryIntelligence:getConfig` — each index's `workspacePath` is joined onto the backend
//!   process's home directory (`os.homedir()`, `~/.eo/worktrees/<KEY>`) with that platform's
//!   separator, which is not in the database either.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::items::{self, Step};
use super::registry;
use super::store::{Store, fold_case};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 3] = ["guards:get", "memory:list", "memory:search"];

/// The channel the registry unblocked, recorded on its own (`ported-knowledge-registry.json`).
pub const REGISTRY_CHANNELS: [&str; 1] = ["registry:get"];

/// The assistant's chats, which the parse verdicts below unblocked, recorded on their own
/// (`ported-knowledge-assist.json`).
pub const ASSIST_CHANNELS: [&str; 1] = ["assist:list"];

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let assist_store = Arc::clone(&store);
    let guards = Arc::clone(&store);
    let list = Arc::clone(&store);
    let registry_store = Arc::clone(&store);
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
        .with_partial("assist:list", move |request: &Request| {
            assist::answer(&assist_store, request)
        })
        .with_partial("registry:get", move |request: &Request| {
            if request.payload.is_some() {
                return Some(answer(request, super::check_void, |()| Ok(None)));
            }
            match registry_store.read(|connection| Ok(registry_get(connection))) {
                Ok(Ok(None)) => None,
                Ok(Ok(Some(view))) => Some(super::ready(super::ok(view))),
                Ok(Err(error)) | Err(error) => Some(answer(request, |_| Ok(()), |()| Err(error))),
            }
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

/// A string's length as zod's `.min`/`.max` count it: in code points, not `.length`'s UTF-16
/// units.
fn zod_length(text: &str) -> usize {
    text.chars().count()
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
        if zod_length(text) > MAX_QUERY_CHARS {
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

/// `prepareQuery(query).match`: the MATCH expression alone, as `similarMemoryNeighbours` asks the
/// index with it (`core::repo::consolidations`); empty where no word is long enough.
pub(crate) fn prepare_match(query: &str) -> String {
    prepare_query(query).matching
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
    store.read(|connection| Ok(workspace_names_on(connection)))?
}

/// [`workspace_names`] on a connection the core's store lends (`memory:get`, W8 C2).
fn workspace_names_on(
    connection: &rusqlite::Connection,
) -> Result<HashMap<String, String>, String> {
    let rows: Vec<(Sql, Sql, Sql)> = (|| {
        let mut statement = connection
            .prepare_cached("SELECT id, kind, config FROM workspaces ORDER BY created_at ASC")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    })()
    .map_err(|error| error.to_string())?;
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

// ── W8 C2: `memory:get`'s reads (`memorySearchRepo.ts`), for the core ──────────────────────

/// `selectEntries(db).where(m.id IN ids)`, each as `toEntry` makes it, by id; `Err` where one fails
/// `MemorySearchEntrySchema` (which throws there).
fn entries_by_id(
    connection: &rusqlite::Connection,
    ids: &[String],
    names: &HashMap<String, String>,
    usage: &Usage,
) -> Result<HashMap<String, Value>, String> {
    let mut found = HashMap::new();
    // `READ_CHUNK`: well under SQLite's limit on bound parameters.
    for chunk in ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let rows = (|| {
            let mut statement = connection.prepare(&format!(
                "SELECT {ENTRY_COLUMNS}, p.name, {ENTRY_PROJECT_ID}, i.key, ci.key, ci.title, m.replaces_id, m.superseded_ids
                 FROM memories m
                 LEFT JOIN projects p ON m.scope_kind = 'project' AND p.id = m.scope_id
                 LEFT JOIN workspaces w ON m.scope_kind = 'workspace' AND w.id = m.scope_id
                 LEFT JOIN items ci ON m.scope_kind = 'container' AND ci.id = m.scope_id
                 LEFT JOIN items i ON i.id = m.source_item_id
                 WHERE m.id IN ({marks})"
            ))?;
            let rows = statement.query_map(rusqlite::params_from_iter(chunk.iter()), Selected::read)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })()
        .map_err(|error| error.to_string())?;
        for row in rows {
            let id = row.entry.id.as_str().unwrap_or_default().to_owned();
            let entry = row
                .entry(names, usage)
                .ok_or("a memory entry fails its own schema (MemorySearchEntrySchema)")?;
            found.insert(id, Value::Object(entry));
        }
    }
    Ok(found)
}

/// A memory entry, the versions its edits replaced (newest first), and the entries it superseded.
pub(crate) type EntryHistory = (Value, Vec<Value>, Vec<Value>);

/// `getMemorySearchEntry(db, id)`, `editedPredecessors(db, entry)` and
/// `supersededEntries(db, entry)`: the entry, the versions its edits replaced (newest first), and
/// the entries it superseded as a note; `None` where no entry has the id.
pub(crate) fn memory_entry_history(
    connection: &rusqlite::Connection,
    id: &str,
) -> Result<Option<EntryHistory>, String> {
    let names = workspace_names_on(connection)?;
    let usage = memory_usage(connection).map_err(|error| error.to_string())?;
    let Some(entry) = entries_by_id(connection, &[id.to_owned()], &names, &usage)?.remove(id)
    else {
        return Ok(None);
    };
    let chain: Vec<String> = (|| {
        let mut statement = connection.prepare(
            "with recursive chain(id, depth) as (
               select memories.replaces_id, 1 from memories where memories.id = ?1 and memories.replaces_id is not null
               union all
               select m.replaces_id, chain.depth + 1 from chain join memories m on m.id = chain.id
               where m.replaces_id is not null and chain.depth < (select count(*) from memories)
             )
             select id, depth from chain order by depth",
        )?;
        let rows = statement.query_map([id], |row| row.get::<_, Sql>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    })()
    .map_err(|error| error.to_string())?
    .into_iter()
    .filter_map(|value| match value {
        Sql::Text(text) => Some(text),
        _ => None,
    })
    .collect();
    let mut seen = HashSet::new();
    let predecessors: Vec<String> = chain
        .into_iter()
        .filter(|link| seen.insert(link.clone()) && link != id)
        .collect();
    let mut found = entries_by_id(connection, &predecessors, &names, &usage)?;
    let replaced = predecessors
        .iter()
        .filter_map(|link| found.remove(link))
        .collect();
    let named: Vec<String> = entry["supersededIds"]
        .as_array()
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .filter(|named| *named != id)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let superseded = if named.is_empty() {
        Vec::new()
    } else {
        let found = entries_by_id(connection, &named, &names, &usage)?;
        named
            .iter()
            .filter_map(|named| found.get(named).cloned())
            .collect()
    };
    Ok(Some((entry, replaced, superseded)))
}

// ── registry:get ───────────────────────────────────────────────────

/// `ACTIVE`'s answer to `registry:get`, or `None` where the TypeScript would compile a role's
/// own definition with ajv in a way this cannot vouch for (`compiledSchemaFor`), which is handed
/// back to the backend.
fn registry_get(connection: &rusqlite::Connection) -> Result<Option<Value>, String> {
    let project = items::active_project_id(connection)?;
    let Some(definitions) = defined_actions(connection)? else {
        return Ok(None);
    };
    let uses = action_uses(connection)?;
    let used = |role: &str, mut action: Value| {
        let name = action["action"].as_str().unwrap_or_default().to_owned();
        let by = uses
            .get(&(role.to_owned(), name))
            .cloned()
            .unwrap_or_default();
        if let Value::Object(fields) = &mut action {
            fields.insert("usedBy".into(), Value::Array(by));
        }
        action
    };
    let roles: Vec<Value> = registry::roles()
        .iter()
        .map(|role| {
            json!({
                "slug": role.slug,
                "prompt": role.prompt,
                "threadReuse": match role.thread_reuse {
                    registry::ThreadReuse::Always(flag) => json!(flag),
                    registry::ThreadReuse::PerConversation => json!(registry::PER_CONVERSATION),
                },
                "actions": role
                    .actions
                    .iter()
                    .map(|facts| used(role.slug, registry::pack_action_view(facts)))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let role_actions: Vec<Value> = definitions
        .into_iter()
        .map(|(role, actions)| {
            let actions: Vec<Value> = actions
                .into_iter()
                .map(|action| used(&role, action))
                .collect();
            json!({ "role": role, "actions": actions })
        })
        .collect();
    let mut view = Map::new();
    view.insert("roles".into(), Value::Array(roles));
    view.insert("roleActions".into(), Value::Array(role_actions));
    view.insert("builtins".into(), Value::Array(registry::builtins_view()));
    view.insert(
        "itemTypes".into(),
        Value::Array(item_types_for(connection, project.as_deref())?),
    );
    view.insert("packs".into(), Value::Array(registry::packs_view()));
    view.insert(
        "entryRuleKinds".into(),
        Value::Array(registry::entry_rule_kinds_view()),
    );
    let settings = action_settings(connection)?;
    if !settings.is_empty() {
        view.insert("actionSettings".into(), Value::Array(settings));
    }
    Ok(Some(Value::Object(view)))
}

/// `itemTypesFor(db, projectId)` as `toRegistryView` writes it: the scope's rows, oldest first,
/// keyed by `packSlug:slug` — a second row under one key takes the first one's place.
pub(crate) fn item_types_for(
    connection: &rusqlite::Connection,
    project: Option<&str>,
) -> Result<Vec<Value>, String> {
    let (scope, parameters) = match project {
        None => ("project_id IS NULL", Vec::new()),
        Some(project) => ("project_id = ?1", vec![Sql::Text(project.into())]),
    };
    let rows = items::all(
        connection,
        &format!(
            "SELECT pack_slug, slug, label, plural, container, spec_shape, action_overrides FROM item_types WHERE {scope} ORDER BY created_at ASC, slug ASC"
        ),
        &parameters,
    )?;
    let mut keys: Vec<String> = Vec::new();
    let mut types: HashMap<String, Value> = HashMap::new();
    for mut row in rows {
        let pack_slug = items::text(items::take(&mut row, 0), "item_types.pack_slug")?;
        let slug = items::text(items::take(&mut row, 1), "item_types.slug")?;
        let shape = items::json_column(&row[5], "item_types.spec_shape")?;
        let overrides = items::json_column(&row[6], "item_types.action_overrides")?;
        let key = format!("{pack_slug}:{slug}");
        let entry = json!({
            "packSlug": pack_slug,
            "slug": slug,
            "label": items::text(items::take(&mut row, 2), "item_types.label")?,
            "plural": items::text(items::take(&mut row, 3), "item_types.plural")?,
            "container": items::js_bool(&row[4]),
            "specShape": items::spec_shape_of(&shape),
            "actionOverrides": action_overrides_of(&overrides),
        });
        if !types.contains_key(&key) {
            keys.push(key.clone());
        }
        types.insert(key, entry);
    }
    Ok(keys
        .into_iter()
        .filter_map(|key| types.remove(&key))
        .collect())
}

/// `actionOverridesOf`: `ActionOverridesSchema.safeParse(value ?? {})`, else none.
pub(crate) fn action_overrides_of(value: &Value) -> Value {
    let empty = Value::Object(Map::new());
    let fields = match value {
        Value::Null => return empty,
        Value::Object(fields) => fields,
        _ => return empty,
    };
    let mut parsed = Map::new();
    for (action, override_) in fields {
        let Some(override_) = override_.as_object() else {
            return empty;
        };
        let word = |key: &str| {
            override_
                .get(key)
                .and_then(Value::as_str)
                .filter(|word| !word.is_empty())
        };
        match (word("schema"), word("resultKey"), word("poster")) {
            (Some(schema), Some(result_key), Some(poster)) if !action.is_empty() => {
                parsed.insert(
                    action.clone(),
                    json!({ "schema": schema, "resultKey": result_key, "poster": poster }),
                );
            }
            _ => return empty,
        }
    }
    Value::Object(parsed)
}

/// `actionSettingsOf(listActionSettings(db))` as the view lists it: by role, then action.
pub(crate) fn action_settings(connection: &rusqlite::Connection) -> Result<Vec<Value>, String> {
    let rows = items::all(
        connection,
        "SELECT role, action, learning_review FROM action_settings ORDER BY role ASC, action ASC",
        &[],
    )?;
    let mut order: Vec<String> = Vec::new();
    let mut by_role: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    for mut row in rows {
        let role = items::text(items::take(&mut row, 0), "action_settings.role")?;
        let action = items::text(items::take(&mut row, 1), "action_settings.action")?;
        let learning_review = items::js_bool(&row[2]);
        let actions = by_role.entry(role.clone()).or_default();
        if actions.is_empty() {
            order.push(role);
        }
        match actions.iter_mut().find(|(name, _)| *name == action) {
            Some(held) => held.1 = learning_review,
            None => actions.push((action, learning_review)),
        }
    }
    Ok(order
        .into_iter()
        .flat_map(|role| {
            let actions = by_role.remove(&role).unwrap_or_default();
            actions.into_iter().map(move |(action, learning_review)| {
                json!({ "role": role, "action": action, "learningReview": learning_review })
            })
        })
        .collect())
}

/// Each role's own definitions as the view lists them, by role.
type RoleActions = Vec<(String, Vec<Value>)>;

/// `UNDISPATCHED_ACTIONS` (`packages/core/src/schemas/actionDefinition.ts`).
const UNDISPATCHED_ACTIONS: [&str; 5] = ["respond", "interpret", "assist", "scenario", "clarify"];
/// `RESERVED_ANSWER_FIELDS`: the generated schema's own properties.
const RESERVED_ANSWER_FIELDS: [&str; 2] = ["result", "summary"];

/// `definedActions(db)` short of the schemas, as `roleActionFactsOf` and `toActionViews` write
/// it: each role's own definitions, by role and then action, skipping a row with no results, an
/// action EO runs for itself, and a pack's own role on its own action. `None` where a row's
/// fields are not ones this can tell ajv compiles (see [`compiles_surely`]).
pub(crate) fn defined_actions(
    connection: &rusqlite::Connection,
) -> Result<Option<RoleActions>, String> {
    let rows = items::all(
        connection,
        "SELECT role, action, description, results, fields FROM action_definitions ORDER BY role ASC, action ASC",
        &[],
    )?;
    let mut by_role: Vec<(String, Vec<(String, Value)>)> = Vec::new();
    for mut row in rows {
        let role = items::text(items::take(&mut row, 0), "action_definitions.role")?;
        let action = items::text(items::take(&mut row, 1), "action_definitions.action")?;
        let description = items::text(items::take(&mut row, 2), "action_definitions.description")?;
        let results = stored_results(&items::json_column(&row[3], "action_definitions.results")?);
        let fields = match items::json_column(&row[4], "action_definitions.fields")? {
            Value::Object(fields) => fields,
            _ => Map::new(),
        };
        if results.is_empty()
            || UNDISPATCHED_ACTIONS.contains(&action.as_str())
            || registry::role_ships_action(&role, &action)
        {
            continue;
        }
        if !compiles_surely(&results, &fields) {
            return Ok(None);
        }
        let view = json!({
            "action": action,
            "description": description,
            "results": results,
            "packShipped": false,
            "fields": fields,
        });
        match by_role.iter_mut().find(|(held, _)| *held == role) {
            Some((_, actions)) => match actions.iter_mut().find(|(name, _)| *name == action) {
                Some(held) => held.1 = view,
                None => actions.push((action, view)),
            },
            None => by_role.push((role, vec![(action, view)])),
        }
    }
    Ok(Some(
        by_role
            .into_iter()
            .map(|(role, actions)| (role, actions.into_iter().map(|(_, view)| view).collect()))
            .collect(),
    ))
}

/// `toResults`: `z.array(ActionResultSchema)`, each `{ key, label, meaning }` strings and
/// nothing else kept; anything else is no results.
fn stored_results(value: &Value) -> Vec<Value> {
    let Some(results) = value.as_array() else {
        return Vec::new();
    };
    let mut parsed = Vec::new();
    for result in results {
        let Some(result) = result.as_object() else {
            return Vec::new();
        };
        match (
            result.get("key").and_then(Value::as_str),
            result.get("label").and_then(Value::as_str),
            result.get("meaning").and_then(Value::as_str),
        ) {
            (Some(key), Some(label), Some(meaning)) => {
                parsed.push(json!({ "key": key, "label": label, "meaning": meaning }));
            }
            _ => return Vec::new(),
        }
    }
    parsed
}

/// Whether ajv certainly compiles the answer document `actionAnswerDocument` makes of this
/// definition (`compiledSchemaFor` drops one that throws). What the save writes is held to a
/// small grammar here — a JSON Schema object of plain keywords, `x-` annotations, and no
/// keyword whose value ajv would reject — and anything outside it (a `pattern`, a `format`, a
/// `$schema` of its own, `oneOf`, a repeated `required` name or result key) is left for the
/// backend, which compiles it.
fn compiles_surely(results: &[Value], fields: &Map<String, Value>) -> bool {
    let keys: Vec<&str> = results
        .iter()
        .filter_map(|result| result["key"].as_str())
        .collect();
    if keys
        .iter()
        .enumerate()
        .any(|(at, key)| keys[..at].contains(key))
    {
        return false;
    }
    for (keyword, value) in fields {
        let fine = match keyword.as_str() {
            "properties" => value
                .as_object()
                .is_none_or(|properties| properties.values().all(plain_schema)),
            "required" => {
                let names: Vec<&str> = value
                    .as_array()
                    .map(|names| {
                        names
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|name| !RESERVED_ANSWER_FIELDS.contains(name))
                            .collect()
                    })
                    .unwrap_or_default();
                !names
                    .iter()
                    .enumerate()
                    .any(|(at, name)| names[..at].contains(name))
            }
            "type" => true,
            "description" | "title" => value.is_string(),
            "additionalProperties" => value.is_boolean() || plain_schema(value),
            other => other.starts_with("x-"),
        };
        if !fine {
            return false;
        }
    }
    true
}

/// One property's schema, in the grammar [`compiles_surely`] vouches for.
fn plain_schema(value: &Value) -> bool {
    const TYPES: [&str; 7] = [
        "string", "number", "integer", "boolean", "array", "object", "null",
    ];
    let Some(schema) = value.as_object() else {
        return value.is_boolean();
    };
    schema
        .iter()
        .all(|(keyword, value)| match keyword.as_str() {
            "type" => match value {
                Value::String(kind) => TYPES.contains(&kind.as_str()),
                Value::Array(kinds) => {
                    !kinds.is_empty()
                        && kinds.iter().enumerate().all(|(at, kind)| {
                            kind.as_str().is_some_and(|kind| TYPES.contains(&kind))
                                && !kinds[..at].contains(kind)
                        })
                }
                _ => false,
            },
            "description" | "title" => value.is_string(),
            "enum" => value.as_array().is_some_and(|values| {
                !values.is_empty()
                    && values
                        .iter()
                        .enumerate()
                        .all(|(at, entry)| !values[..at].contains(entry))
            }),
            "items" | "additionalProperties" => plain_schema(value),
            "properties" => value
                .as_object()
                .is_some_and(|properties| properties.values().all(plain_schema)),
            "required" => value.as_array().is_some_and(|names| {
                names
                    .iter()
                    .enumerate()
                    .all(|(at, name)| name.is_string() && !names[..at].contains(name))
            }),
            "minLength" | "maxLength" | "minItems" | "maxItems" => value
                .as_f64()
                .is_some_and(|number| number >= 0.0 && number.fract() == 0.0),
            "minimum" | "maximum" => value.is_number(),
            "default" | "examples" => true,
            other => other.starts_with("x-"),
        })
}

/// `actionUses(db)`: every agent step in a live pipeline (`listPipelines`, every project), and
/// in every older version unfinished work is still on (`olderVersionsInUse`), by the kind of
/// the agent it names and its entry action — a step the current graph defines that way said
/// once.
fn action_uses(
    connection: &rusqlite::Connection,
) -> Result<HashMap<(String, String), Vec<Value>>, String> {
    let mut agents: HashMap<String, String> = HashMap::new();
    for mut row in items::all(connection, "SELECT id, role, config FROM agents", &[])? {
        items::json_column(&row[2], "agents.config")?;
        agents.insert(
            items::text(items::take(&mut row, 0), "agents.id")?,
            items::text(items::take(&mut row, 1), "agents.role")?,
        );
    }
    let mut uses: HashMap<(String, String), Vec<Value>> = HashMap::new();
    let mut add = |step: &Step, pipeline_name: &str, finishing: Option<(Value, Value)>| {
        let kind = match (step.kind.as_str(), &step.agent_id) {
            ("agent", Some(agent)) => agents.get(agent),
            _ => None,
        };
        let (Some(kind), Some(action)) = (kind, &step.entry_action) else {
            return;
        };
        let held = uses.entry((kind.clone(), action.clone())).or_default();
        if finishing.is_some()
            && held
                .iter()
                .any(|used| used["stepId"] == step.id.as_str() && used.get("finishing").is_none())
        {
            return;
        }
        let mut used = json!({
            "pipelineId": step.pipeline_id,
            "pipelineName": pipeline_name,
            "stepId": step.id,
            "stepName": step.name,
        });
        if let (Some((version, items)), Value::Object(fields)) = (finishing, &mut used) {
            fields.insert(
                "finishing".into(),
                json!({ "version": version, "items": items }),
            );
        }
        held.push(used);
    };
    let columns = super::pipelines::PIPELINE_JSON.join(", ");
    let pipelines = items::all(
        connection,
        &format!(
            "SELECT id, name, archived_at, {columns} FROM pipelines WHERE trial_at IS NULL ORDER BY position ASC, id ASC"
        ),
        &[],
    )?;
    for mut row in pipelines {
        for (index, column) in super::pipelines::PIPELINE_JSON.iter().enumerate() {
            items::json_column(&row[3 + index], column)?;
        }
        if row[2] != Sql::Null {
            continue;
        }
        let id = items::text(items::take(&mut row, 0), "pipelines.id")?;
        let name = items::text(items::take(&mut row, 1), "pipelines.name")?;
        let steps = items::all(
            connection,
            &format!(
                "SELECT {} FROM pipeline_steps WHERE pipeline_id = ?1 AND retired_version IS NULL ORDER BY position ASC",
                items::STEP_COLUMNS
            ),
            &[Sql::Text(id.clone())],
        )?;
        for step in steps {
            add(&items::live_step(step)?, &name, None);
        }
        for (number, steps, count) in older_versions_in_use(connection, &id)? {
            for step in &steps {
                add(step, &name, Some((number.clone(), count.clone())));
            }
        }
    }
    Ok(uses)
}

/// `olderVersionsInUse(db, pipelineId)`: each older version some unarchived item still stands
/// on a step of that is not terminal there, newest first, with its steps and that count.
pub(crate) fn older_versions_in_use(
    connection: &rusqlite::Connection,
    pipeline_id: &str,
) -> Result<Vec<(Value, Vec<Step>, Value)>, String> {
    let current = items::all(
        connection,
        "SELECT current_version_id FROM pipelines WHERE id = ?1",
        &[Sql::Text(pipeline_id.into())],
    )?
    .into_iter()
    .next()
    .map(|mut row| items::optional_text(items::take(&mut row, 0), "pipelines.current_version_id"))
    .transpose()?
    .flatten();
    let standing: Vec<(String, String)> = items::all(
        connection,
        "SELECT pipeline_version_id, step_id FROM items WHERE (pipeline_id = ?1 AND archived_at IS NULL AND pipeline_version_id IS NOT NULL AND step_id IS NOT NULL)",
        &[Sql::Text(pipeline_id.into())],
    )?
    .into_iter()
    .map(|mut row| {
        Ok((
            items::text(items::take(&mut row, 0), "items.pipeline_version_id")?,
            items::text(items::take(&mut row, 1), "items.step_id")?,
        ))
    })
    .collect::<Result<_, String>>()?;
    let mut seen: Vec<&String> = Vec::new();
    let mut in_use: Vec<(f64, Value, Vec<Step>, Value)> = Vec::new();
    for (version_id, _) in &standing {
        if seen.contains(&version_id) || current.as_ref() == Some(version_id) {
            continue;
        }
        seen.push(version_id);
        let Some(row) = items::all(
            connection,
            "SELECT number, steps, routes, entry_step_id, entry_rules FROM pipeline_versions WHERE id = ?1",
            &[Sql::Text(version_id.clone())],
        )?
        .into_iter()
        .next() else {
            continue;
        };
        let steps = items::json_column(&row[1], "pipeline_versions.steps")?;
        let routes = items::json_column(&row[2], "pipeline_versions.routes")?;
        let rules = items::json_column(&row[4], "pipeline_versions.entry_rules")?;
        let Some(steps) = items::snapshot::steps(&steps, &routes, &row[3], &rules) else {
            continue;
        };
        let mut unfinished = 0_u32;
        for (version, step_id) in &standing {
            if version != version_id {
                continue;
            }
            let terminal = match steps.iter().find(|step| &step.id == step_id) {
                Some(step) => Some(step.is_terminal),
                None => items::get_step(connection, step_id)?.map(|step| step.is_terminal),
            };
            if terminal == Some(false) {
                unfinished += 1;
            }
        }
        if unfinished > 0 {
            let number = js(&row[0]);
            in_use.push((
                number.as_f64().unwrap_or(f64::NAN),
                number,
                steps,
                json!(unfinished),
            ));
        }
    }
    in_use.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(in_use
        .into_iter()
        .map(|(_, number, steps, count)| (number, steps, count))
        .collect())
}

// ── assist:list ─────────────────────────────────────────────────────

/// `assist:list` (`listAssist`, `ipc/assistCommands.ts`): the assistant's chats on the active
/// project, the open ones in the person's order and then the earlier ones, each with the state
/// its rail mark draws (`chatState`).
mod assist {
    use std::cmp::Ordering;
    use std::collections::{HashMap, HashSet};

    use rusqlite::Connection;
    use rusqlite::types::Value as Sql;
    use serde_json::{Value, json};

    use super::super::js;
    use super::super::store::Store;
    use super::assist_results::{
        CardsVerdict, assist_output_cards, discussion_output_has_proposal,
    };
    use super::{items, js_trim};
    use crate::router::{Answer, Request};

    type Read<T> = Result<T, String>;

    /// `ASSIST_STEP` and `ASSIST_ACTION` (`roles/conversationSteps.ts`).
    const ASSIST: &str = "assist";
    /// `ASSIST_SETTINGS_KEY`: the room's own object in `items.spec`.
    const SPEC_KEY: &str = "assist";
    const RESUMED_FIELD: &str = "resumedAt";
    const SHOWN_KEY: &str = "assist.shownConversationId";
    const ORDER_KEY: &str = "assist.openOrder";
    /// `PROPOSAL_KIND` (`roles/proposal.ts`).
    const PROPOSAL_KIND: &str = "decision";
    const TITLE_LENGTH: usize = 80;
    const EMPTY_TITLE: &str = "Assistant";

    /// What the handler came to.
    enum Listed {
        Answer(Value),
        /// A chat whose state turns on a stored result this cannot vouch for, or a title the
        /// answer cannot carry: the backend answers it.
        HandBack,
    }

    /// `handleIpcRequest` around `listAssist`. `None` hands the request back, unchanged.
    pub(super) fn answer(store: &Store, request: &Request) -> Option<Answer> {
        let channel = &request.channel;
        if let Err(issues) = super::super::check_void(request.payload.as_ref()) {
            return Some(super::super::ready(super::super::refused(channel, issues)));
        }
        let read = store
            .read(|connection| Ok(list(connection)))
            .and_then(|it| it);
        Some(super::super::ready(match read {
            Ok(Listed::HandBack) => return None,
            Ok(Listed::Answer(answer)) if holds_to_schema(&answer) => super::super::ok(answer),
            Ok(Listed::Answer(_)) => json!({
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
        }))
    }

    /// `AssistChatSchema`, each chat.
    fn holds_to_schema(answer: &Value) -> bool {
        answer["conversations"].as_array().is_some_and(|chats| {
            chats.iter().all(|chat| {
                ["id", "key", "title"]
                    .iter()
                    .all(|key| chat[*key].is_string())
                    && ["startedAt", "lastActivityAt"]
                        .iter()
                        .all(|key| chat[*key].as_f64().is_some_and(f64::is_finite))
            })
        })
    }

    // ── Rows ────────────────────────────────────────────────────────

    fn js_value(value: &Sql) -> Value {
        super::js(value)
    }

    /// A JSON column as drizzle reads it: `JSON.parse` of what the driver hands over.
    fn json_column(value: &Sql, what: &str) -> Read<Value> {
        let text = match value {
            Sql::Null => return Ok(Value::Null),
            Sql::Text(text) => text.clone(),
            Sql::Integer(number) => number.to_string(),
            Sql::Real(number) => super::js_number(*number).to_string(),
            Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        };
        serde_json::from_str(&text).map_err(|error| format!("{what}: JSON.parse: {error}"))
    }

    fn text_of(value: &Sql, what: &str) -> Read<Option<String>> {
        match value {
            Sql::Null => Ok(None),
            Sql::Text(text) => Ok(Some(text.clone())),
            _ => Err(format!("{what} is not text")),
        }
    }

    /// One assistant chat, as `listItemsOnStepIncludingArchived` hydrates it.
    struct Chat {
        id: String,
        key: Value,
        project_id: Option<String>,
        archived: bool,
        created_at: Value,
        spec: Value,
    }

    /// `Number(value)`, as `-` and `Math.max` take it.
    fn number(value: &Value) -> f64 {
        js::to_number(value)
    }

    /// `listItemsOnStepIncludingArchived(db, ASSIST_STEP)`: every item on the step joined to its
    /// type, its `spec` and its extensions parsed.
    fn chats(connection: &Connection) -> Read<Vec<Chat>> {
        let from = "FROM items INNER JOIN item_types ON items.type_id = item_types.id WHERE items.step_id = ?1";
        let rows = items::all(
            connection,
            &format!(
                "SELECT items.id, items.key, items.project_id, items.archived_at, items.created_at, items.spec {from}"
            ),
            &[Sql::Text(ASSIST.into())],
        )?;
        let mut chats = Vec::with_capacity(rows.len());
        for row in &rows {
            chats.push(Chat {
                id: text_of(&row[0], "items.id")?.unwrap_or_default(),
                key: js_value(&row[1]),
                project_id: text_of(&row[2], "items.project_id")?,
                archived: row[3] != Sql::Null,
                created_at: js_value(&row[4]),
                spec: json_column(&row[5], "items.spec")?,
            });
        }
        if !chats.is_empty() {
            for row in items::all(
                connection,
                &format!(
                    "SELECT item_extensions.data FROM item_extensions WHERE item_extensions.item_id IN (SELECT items.id {from})"
                ),
                &[Sql::Text(ASSIST.into())],
            )? {
                json_column(&row[0], "item_extensions.data")?;
            }
        }
        Ok(chats)
    }

    /// `scopeOf(conversation)[RESUMED_FIELD]`, where it is a finite number.
    fn resumed_at(chat: &Chat) -> f64 {
        chat.spec
            .get(SPEC_KEY)
            .filter(|scope| scope.is_object())
            .and_then(|scope| scope.get(RESUMED_FIELD))
            .and_then(Value::as_f64)
            .filter(|at| at.is_finite())
            .unwrap_or(0.0)
    }

    /// `chatProjectKey`.
    fn project_key<'a>(project: Option<&'a str>, first: Option<&'a str>) -> &'a str {
        project.or(first).unwrap_or("")
    }

    /// One comment, as `commentToDomain` reads it.
    #[derive(Clone)]
    struct Comment {
        id: String,
        author_type: Value,
        run_id: Option<String>,
        parent_id: Option<String>,
        body: String,
        kind: Value,
        created_at: f64,
    }

    impl Comment {
        fn is_by(&self, author: &str) -> bool {
            self.author_type.as_str() == Some(author)
        }

        fn is(&self, kind: &str) -> bool {
            self.kind.as_str() == Some(kind)
        }
    }

    const COMMENT_COLUMNS: &str = "comments.id, comments.author_type, comments.run_id, comments.parent_id, comments.body, comments.kind, comments.created_at, comments.options, comments.attachments";

    fn comment(row: &[Sql]) -> Read<Comment> {
        json_column(&row[7], "comments.options")?;
        json_column(&row[8], "comments.attachments")?;
        Ok(Comment {
            id: text_of(&row[0], "comments.id")?.unwrap_or_default(),
            author_type: js_value(&row[1]),
            run_id: text_of(&row[2], "comments.run_id")?,
            parent_id: text_of(&row[3], "comments.parent_id")?,
            body: match js_value(&row[4]) {
                Value::String(body) => body,
                other => other.to_string(),
            },
            kind: js_value(&row[5]),
            created_at: number(&js_value(&row[6])),
        })
    }

    /// `threadOpening`: the thread's first comment, and the first a person posted at its top.
    fn thread_opening(
        connection: &Connection,
        id: &str,
    ) -> Read<(Option<Comment>, Option<Comment>)> {
        let first = items::all(
            connection,
            &format!("SELECT {COMMENT_COLUMNS} FROM comments WHERE comments.item_id = ?1 ORDER BY comments.created_at, comments.id LIMIT 1"),
            &[Sql::Text(id.into())],
        )?
        .first()
        .map(|row| comment(row))
        .transpose()?;
        if let Some(first) = &first
            && first.is_by("human")
            && first.parent_id.is_none()
        {
            let from_person = first.clone();
            return Ok((Some(from_person.clone()), Some(from_person)));
        }
        let from_person = items::all(
            connection,
            &format!("SELECT {COMMENT_COLUMNS} FROM comments WHERE (comments.item_id = ?1 AND comments.author_type = 'human' AND comments.parent_id IS NULL) ORDER BY comments.created_at, comments.id LIMIT 1"),
            &[Sql::Text(id.into())],
        )?
        .first()
        .map(|row| comment(row))
        .transpose()?;
        Ok((first, from_person))
    }

    /// The title a row in the list is named by: the opening's first non-blank line, cut to
    /// `TITLE_LENGTH` code units. `None` where the cut would split a character in two, which the
    /// answer's JSON cannot carry here.
    fn title_of(body: &str) -> Option<String> {
        let line = body
            .split('\n')
            .find(|candidate| !js_trim(candidate).is_empty())
            .map_or("", js_trim);
        if line.is_empty() {
            return Some("Attachments".into());
        }
        let units: Vec<u16> = line.encode_utf16().collect();
        if units.len() <= TITLE_LENGTH {
            return Some(line.to_owned());
        }
        let cut = String::from_utf16(&units[..TITLE_LENGTH - 1]).ok()?;
        let kept = cut.trim_end_matches(|c: char| super::is_js_space(c));
        Some(format!("{kept}…"))
    }

    // ── A chat's state ──────────────────────────────────────────────

    /// One run, as `getRun` reads it: its action and result, every JSON column parsed.
    struct Run {
        action: Value,
        result: Value,
    }

    /// The thread as `threadOf` holds it, its runs read once.
    struct Thread<'c> {
        connection: &'c Connection,
        comments: Vec<Comment>,
        runs: HashMap<String, Option<Run>>,
    }

    impl Thread<'_> {
        fn run(&mut self, id: &str) -> Read<Option<&Run>> {
            if !self.runs.contains_key(id) {
                let run = items::all(
                    self.connection,
                    "SELECT action, result, verification, checks, dispatched_in FROM runs WHERE id = ?1",
                    &[Sql::Text(id.into())],
                )?
                .first()
                .map(|row| -> Read<Run> {
                    for (index, column) in [(2, "runs.verification"), (3, "runs.checks"), (4, "runs.dispatched_in")] {
                        json_column(&row[index], column)?;
                    }
                    Ok(Run {
                        action: js_value(&row[0]),
                        result: json_column(&row[1], "runs.result")?,
                    })
                })
                .transpose()?;
                self.runs.insert(id.to_owned(), run);
            }
            Ok(self.runs.get(id).and_then(Option::as_ref))
        }

        /// `isAssistProposal`.
        fn is_proposal(&mut self, index: usize) -> Read<bool> {
            let comment = &self.comments[index];
            let Some(run) = comment.run_id.clone() else {
                return Ok(false);
            };
            if !comment.is(PROPOSAL_KIND) {
                return Ok(false);
            }
            Ok(self
                .run(&run)?
                .is_some_and(|run| run.action.as_str() == Some(ASSIST)))
        }

        /// `parsedResultOf(thread.run(runId)?.result ?? null)`, which throws on a result that is
        /// a string, a number or a boolean (`"parsed" in result`).
        fn parsed_result(&mut self, run: &str) -> Read<Value> {
            let result = self.run(run)?.map_or(Value::Null, |run| run.result.clone());
            match result {
                Value::Null => Ok(Value::Null),
                Value::Object(fields) => Ok(match fields.get("parsed") {
                    Some(parsed) => parsed.clone(),
                    None => Value::Object(fields),
                }),
                Value::Array(items) => Ok(Value::Array(items)),
                other => Err(format!("TypeError: cannot use 'in' on the result {other}")),
            }
        }

        /// `agentCommentsOf(runId)`.
        fn agent_comments(&self, run: &str) -> Vec<&Comment> {
            self.comments
                .iter()
                .filter(|comment| comment.run_id.as_deref() == Some(run) && comment.is_by("agent"))
                .collect()
        }

        /// `under(commentId)`.
        fn under(&self, id: &str) -> Vec<&Comment> {
            self.comments
                .iter()
                .filter(|comment| comment.parent_id.as_deref() == Some(id))
                .collect()
        }
    }

    /// A comparator's number as `sort` reads it: its sign, or `None` for 0 and `NaN`, which a
    /// `||` passes over to what follows it.
    fn by_difference(difference: f64) -> Option<Ordering> {
        if difference < 0.0 {
            Some(Ordering::Less)
        } else if difference > 0.0 {
            Some(Ordering::Greater)
        } else {
            None
        }
    }

    /// `difference || (a.id < b.id ? 1 : -1)`: newest first, a tie the later id first.
    fn newest_first(difference: f64, a: &str, b: &str) -> Ordering {
        by_difference(difference).unwrap_or_else(|| {
            if js::utf16_cmp(a, b) == Ordering::Less {
                Ordering::Greater
            } else {
                Ordering::Less
            }
        })
    }

    /// `headedIndex(body, count)`: the card a body is headed with.
    fn headed_index(body: &str, count: usize) -> Option<usize> {
        let rest = body.strip_prefix("**Card ")?;
        let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
        let first = digits(rest);
        if first == 0 {
            return None;
        }
        let (index, rest) = rest.split_at(first);
        let rest = rest.strip_prefix(" of ")?;
        let second = digits(rest);
        if second == 0 {
            return None;
        }
        let (of, rest) = rest.split_at(second);
        rest.strip_prefix(".** ")?;
        let of: f64 = of.parse().ok()?;
        #[allow(clippy::cast_precision_loss)]
        if of != count as f64 {
            return None;
        }
        let index: f64 = index.parse::<f64>().ok()? - 1.0;
        #[allow(clippy::cast_precision_loss)]
        if index >= 0.0 && index < count as f64 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            return Some(index as usize);
        }
        None
    }

    /// Whether one proposal is spent (`approvableIds`' `spent`), or `None` where that turns on a
    /// stored result this cannot vouch for.
    fn spent(
        thread: &mut Thread<'_>,
        index: usize,
        answered: &HashSet<String>,
    ) -> Read<Option<bool>> {
        let (id, run, by_agent, body) = {
            let comment = &thread.comments[index];
            (
                comment.id.clone(),
                comment.run_id.clone().unwrap_or_default(),
                comment.is_by("agent"),
                comment.body.clone(),
            )
        };
        // `assistCardView`: the cards the reply draws, by their index in its `cards`.
        let mut drawn: Vec<usize> = Vec::new();
        let mut count = 0;
        if by_agent {
            let value = thread.parsed_result(&run)?;
            let last = thread
                .agent_comments(&run)
                .last()
                .is_some_and(|last| last.id == id);
            count = match assist_output_cards(&value) {
                CardsVerdict::Count(count) => count,
                CardsVerdict::Unsure if last => return Ok(None),
                CardsVerdict::Unsure => 0,
            };
            if count > 0 && last {
                if count == 1 {
                    drawn.push(0);
                } else {
                    for part in body.split("\n\n") {
                        if let Some(heading) = headed_index(part, count)
                            && !drawn.contains(&heading)
                        {
                            drawn.push(heading);
                        }
                    }
                }
            }
        }
        if !drawn.is_empty() {
            // `cardOutcome`, each card.
            let under = thread.under(&id);
            return Ok(Some(drawn.iter().all(|card| {
                under.iter().any(|entry| {
                    (entry.is("approval") || entry.is("rejection"))
                        && if count > 1 {
                            headed_index(&entry.body, count) == Some(*card)
                        } else {
                            *card == 0
                        }
                })
            })));
        }
        if !answered.contains(&id) {
            return Ok(Some(false));
        }
        // `proposalSummaryOf`: the work proposal in this comment's slot of its run's result.
        let value = thread.parsed_result(&run)?;
        let slot = thread
            .agent_comments(&run)
            .iter()
            .filter(|entry| entry.is(PROPOSAL_KIND) || entry.is("rejection"))
            .position(|entry| entry.id == id);
        let proposal = slot.is_some_and(|slot| discussion_output_has_proposal(&value, slot));
        if !proposal {
            return Ok(Some(true));
        }
        Ok(Some(
            thread.under(&id).iter().any(|entry| !entry.is("rejection")),
        ))
    }

    /// `answerableQuestionIds(...).size > 0`.
    fn has_answerable_question(comments: &[Comment]) -> bool {
        let questions: Vec<usize> = comments
            .iter()
            .enumerate()
            .filter(|(_, comment)| comment.is("question") && comment.is_by("agent"))
            .map(|(index, _)| index)
            .collect();
        let Some(&newest) = questions.last() else {
            return false;
        };
        let moved_on = comments[newest + 1..]
            .iter()
            .any(|comment| comment.is_by("human") && comment.parent_id.is_none());
        if moved_on {
            return false;
        }
        let answered: HashSet<&str> = comments
            .iter()
            .filter(|comment| comment.is_by("human"))
            .filter_map(|comment| comment.parent_id.as_deref())
            .filter(|parent| !parent.is_empty())
            .collect();
        questions
            .iter()
            .map(|index| &comments[*index])
            .filter(|question| question.run_id == comments[newest].run_id)
            .any(|question| !answered.contains(question.id.as_str()))
    }

    /// `chatState`, for a chat neither put away nor working: `None` hands it back.
    fn waiting(connection: &Connection, chat: &Chat) -> Read<Option<bool>> {
        let rows = items::all(
            connection,
            &format!(
                "SELECT {COMMENT_COLUMNS} FROM comments WHERE comments.item_id = ?1 ORDER BY comments.created_at, comments.id"
            ),
            &[Sql::Text(chat.id.clone())],
        )?;
        let mut comments = rows
            .iter()
            .map(|row| comment(row))
            .collect::<Read<Vec<_>>>()?;
        // `threadOf`: by `(createdAt, id)`, as JavaScript compares them.
        comments.sort_by(|a, b| {
            by_difference(a.created_at - b.created_at).unwrap_or_else(|| {
                if js::utf16_cmp(&a.id, &b.id) == Ordering::Less {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            })
        });
        if has_answerable_question(&comments) {
            return Ok(Some(true));
        }
        let answered: HashSet<String> = comments
            .iter()
            .filter_map(|comment| comment.parent_id.clone())
            .collect();
        let mut thread = Thread {
            connection,
            comments,
            runs: HashMap::new(),
        };
        let mut open = false;
        let mut unsure = false;
        for index in 0..thread.comments.len() {
            if !thread.is_proposal(index)? {
                continue;
            }
            match spent(&mut thread, index, &answered)? {
                Some(false) => open = true,
                Some(true) => {}
                None => unsure = true,
            }
        }
        Ok(if open {
            Some(true)
        } else if unsure {
            None
        } else {
            Some(false)
        })
    }

    // ── The list ────────────────────────────────────────────────────

    /// `listAssist`.
    fn list(connection: &Connection) -> Read<Listed> {
        let working: HashSet<Value> = items::all(
            connection,
            "SELECT item_id, result, verification, checks, dispatched_in FROM runs WHERE status IN ('queued', 'running')",
            &[],
        )?
        .iter()
        .map(|row| -> Read<Value> {
            for (index, column) in [(1, "runs.result"), (2, "runs.verification"), (3, "runs.checks"), (4, "runs.dispatched_in")] {
                json_column(&row[index], column)?;
            }
            Ok(js_value(&row[0]))
        })
        .collect::<Read<_>>()?;
        let active = items::active_project_id(connection)?;
        let threads = match threads(connection, active.as_deref())? {
            Some(threads) => threads,
            None => return Ok(Listed::HandBack),
        };
        let mut conversations = Vec::with_capacity(threads.len());
        for (chat, title, last_activity, shown) in threads {
            let state = if chat.archived {
                "idle"
            } else if working.contains(&json!(chat.id)) {
                "working"
            } else {
                match waiting(connection, &chat)? {
                    None => return Ok(Listed::HandBack),
                    Some(true) => "waiting",
                    Some(false) => "idle",
                }
            };
            conversations.push(json!({
                "id": chat.id,
                "key": chat.key,
                "title": title,
                "startedAt": chat.created_at,
                "lastActivityAt": js::number(last_activity),
                "live": !chat.archived,
                "shown": shown,
                "state": state,
            }));
        }
        Ok(Listed::Answer(json!({ "conversations": conversations })))
    }

    /// `listAssistThreads(db, projectId)`: each chat with its title, last activity and whether
    /// it is the one on show. `None` where a title cannot be carried.
    #[allow(clippy::type_complexity)]
    fn threads(
        connection: &Connection,
        project: Option<&str>,
    ) -> Read<Option<Vec<(Chat, String, f64, bool)>>> {
        let shelved: HashSet<String> = items::all(
            connection,
            "SELECT items.id FROM items INNER JOIN projects ON projects.id = items.project_id WHERE projects.archived_at IS NOT NULL",
            &[],
        )?
        .iter()
        .filter_map(|row| match &row[0] {
            Sql::Text(id) => Some(id.clone()),
            _ => None,
        })
        .collect();
        let first = items::all(
            connection,
            "SELECT id FROM projects ORDER BY created_at ASC",
            &[],
        )?
        .first()
        .map(|row| text_of(&row[0], "projects.id"))
        .transpose()?
        .flatten();
        let wanted = project_key(project, first.as_deref()).to_owned();
        let on_project =
            |chat: &Chat| project_key(chat.project_id.as_deref(), first.as_deref()) == wanted;

        let all = chats(connection)?;
        // `liveAssistConversations(db, projectId)`: newest started first.
        let mut live: Vec<&Chat> = all
            .iter()
            .filter(|chat| !chat.archived && !shelved.contains(&chat.id))
            .collect();
        live.sort_by(|a, b| {
            newest_first(number(&b.created_at) - number(&a.created_at), &a.id, &b.id)
        });
        live.retain(|chat| on_project(chat));

        // `shownAssistConversation`.
        let (by_project, legacy) = match items::setting(connection, SHOWN_KEY)? {
            Some(Value::String(legacy)) => (HashMap::new(), Some(legacy)),
            Some(Value::Object(stored)) => (
                stored
                    .into_iter()
                    .filter_map(|(key, value)| match value {
                        Value::String(id) => Some((key, id)),
                        _ => None,
                    })
                    .collect::<HashMap<_, _>>(),
                None,
            ),
            _ => (HashMap::new(), None),
        };
        let stored = by_project.get(&wanted).cloned().or(legacy);
        let shown_id = stored
            .and_then(|stored| live.iter().find(|chat| chat.id == stored))
            .or_else(|| live.first())
            .map(|chat| chat.id.clone());

        // `orderedAssistConversations`: the ones with no place first, then by place.
        let mut place: HashMap<String, usize> = HashMap::new();
        if let Some(Value::Array(ids)) = items::setting(connection, ORDER_KEY)? {
            for (index, id) in ids.iter().filter_map(Value::as_str).enumerate() {
                place.insert(id.to_owned(), index);
            }
        }
        let mut placed: Vec<&Chat> = live
            .iter()
            .copied()
            .filter(|chat| place.contains_key(&chat.id))
            .collect();
        placed.sort_by_key(|chat| place[&chat.id]);
        let ordered: HashMap<String, usize> = live
            .iter()
            .copied()
            .filter(|chat| !place.contains_key(&chat.id))
            .chain(placed)
            .enumerate()
            .map(|(index, chat)| (chat.id.clone(), index))
            .collect();

        let ids: Vec<String> = all
            .iter()
            .filter(|chat| !shelved.contains(&chat.id) && on_project(chat))
            .map(|chat| chat.id.clone())
            .collect();
        let mut newest: HashMap<String, Value> = HashMap::new();
        if !ids.is_empty() {
            let marks = items::marks(1, ids.len());
            let parameters: Vec<Sql> = ids.iter().map(|id| Sql::Text(id.clone())).collect();
            for row in items::all(
                connection,
                &format!(
                    "SELECT comments.item_id, max(comments.created_at) FROM comments WHERE comments.item_id IN {marks} GROUP BY comments.item_id"
                ),
                &parameters,
            )? {
                if let Sql::Text(id) = &row[0] {
                    newest.insert(id.clone(), js_value(&row[1]));
                }
            }
        }

        let mut threads = Vec::new();
        for chat in all {
            if shelved.contains(&chat.id) || !on_project(&chat) {
                continue;
            }
            let shown = shown_id.as_deref() == Some(chat.id.as_str());
            // `lastSpokeAmong`: `Math.max`, which is `NaN` where any of them is.
            let spoke = [
                number(&chat.created_at),
                newest.get(&chat.id).map_or(0.0, number),
                resumed_at(&chat),
            ];
            let last_activity = if spoke.iter().any(|at| at.is_nan()) {
                f64::NAN
            } else {
                spoke.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            };
            let (first_comment, from_person) = thread_opening(connection, &chat.id)?;
            let opener =
                first_comment.filter(|first| first.is_by("engine") && first.parent_id.is_none());
            let title = match from_person.or(opener) {
                None if chat.archived => continue,
                None => EMPTY_TITLE.to_owned(),
                Some(first) => match title_of(&first.body) {
                    Some(title) => title,
                    None => return Ok(None),
                },
            };
            threads.push((chat, title, last_activity, shown));
        }
        threads.sort_by(|a, b| {
            let ours = ordered.get(&a.0.id);
            let theirs = ordered.get(&b.0.id);
            if ours.is_some() || theirs.is_some() {
                return match (ours, theirs) {
                    (Some(ours), Some(theirs)) => ours.cmp(theirs),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                };
            }
            newest_first(b.2 - a.2, &a.0.id, &b.0.id)
        });
        Ok(Some(threads))
    }
}

/// The parse verdicts `assist:list` turns on, of a run's stored result (`parsedResultOf`): how
/// many cards `AssistOutputSchema` reads off an `assist` result, and whether
/// `DiscussionOutputSchema` reads a work proposal in a given slot. Public so that the corpus of
/// verdicts the TypeScript gives (`ported-knowledge-assist-corpus.json`) can hold them.
pub mod assist_results {
    use serde_json::{Map, Value};

    use super::{MAX_SAFE, is_js_space, js_trim};

    /// `MAX_ASSIST_CARDS`.
    const MAX_CARDS: usize = 20;
    /// `KEEP_PIPELINE_CARD_KIND`.
    const KEEP_PIPELINE: &str = "pipelineKeepMine";

    /// What `AssistOutputSchema.safeParse(value)` leaves of `cards`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CardsVerdict {
        /// The parse's `cards.length`, or 0 where it fails.
        Count(usize),
        /// A result whose verdict turns on a whole pipeline draft beside a lone
        /// `pipelineKeepMine` card: not judged here.
        Unsure,
    }

    /// `(output?.cards ?? []).length` of `AssistOutputSchema.safeParse(value)`.
    ///
    /// Only a result carrying cards is judged at all: with none, the answer is 0 whether it
    /// parses or not. With cards, the schema lets nothing else that is a card of its own come
    /// beside them, so a result parses exactly when its message is one, every card is one, and
    /// everything else is absent or empty — except a lone `pipelineKeepMine` beside drafts, whose
    /// drafts are not judged here.
    pub fn assist_output_cards(value: &Value) -> CardsVerdict {
        let value = cards_for_card(value);
        let Some(fields) = value.as_object() else {
            return CardsVerdict::Count(0);
        };
        let cards = match fields.get("cards") {
            Some(Value::Array(cards)) if !cards.is_empty() => cards,
            _ => return CardsVerdict::Count(0),
        };
        let empty = |key: &str| match fields.get(key) {
            None => true,
            Some(Value::Array(items)) => items.is_empty(),
            Some(_) => false,
        };
        let null = |key: &str| matches!(fields.get(key), None | Some(Value::Null));
        let fails = cards.len() > MAX_CARDS
            || !filled(fields.get("message"))
            || !empty("questions")
            || !empty("proposals")
            || !empty("modules")
            || !null("change")
            || !null("changeProposalId")
            || !cards.iter().all(card);
        if fails {
            return CardsVerdict::Count(0);
        }
        if fields.contains_key("draft") {
            let keep =
                cards.len() == 1 && cards[0].get("kind") == Some(&Value::from(KEEP_PIPELINE));
            return if keep {
                CardsVerdict::Unsure
            } else {
                CardsVerdict::Count(0)
            };
        }
        if empty("alternatives") && empty("actions") && null("trial") {
            CardsVerdict::Count(cards.len())
        } else {
            CardsVerdict::Count(0)
        }
    }

    /// `cardsForCard`: a result stored before EO-862 says `card`, one or none.
    fn cards_for_card(value: &Value) -> Value {
        let Some(fields) = value.as_object() else {
            return value.clone();
        };
        if !fields.contains_key("card") {
            return value.clone();
        }
        let mut rest: Map<String, Value> = fields.clone();
        let card = rest.remove("card");
        if rest.contains_key("cards") {
            return Value::Object(rest);
        }
        let cards = match card {
            None | Some(Value::Null) => Vec::new(),
            Some(card) => vec![card],
        };
        rest.insert("cards".into(), Value::Array(cards));
        Value::Object(rest)
    }

    /// Whether `DiscussionOutputSchema.safeParse(value)` succeeds with a proposal at `index`.
    pub fn discussion_output_has_proposal(value: &Value, index: usize) -> bool {
        let Some(fields) = value.as_object() else {
            return false;
        };
        let proposals = match fields.get("proposals") {
            Some(Value::Array(proposals)) if index < proposals.len() => proposals,
            _ => return false,
        };
        // A turn either asks or proposes: with proposals, any question fails the parse.
        let no_questions = match fields.get("questions") {
            None => true,
            Some(Value::Array(questions)) => questions.is_empty(),
            Some(_) => false,
        };
        filled(fields.get("message")) && no_questions && proposals.iter().all(proposal)
    }

    // ── zod's primitives ────────────────────────────────────────────

    fn string(value: Option<&Value>) -> bool {
        matches!(value, Some(Value::String(_)))
    }

    /// `z.string().min(1)`.
    fn filled(value: Option<&Value>) -> bool {
        matches!(value, Some(Value::String(text)) if !text.is_empty())
    }

    /// `z.string().trim().min(1)`.
    fn filled_trimmed(value: Option<&Value>) -> bool {
        matches!(value, Some(Value::String(text)) if !js_trim(text).is_empty())
    }

    fn boolean(value: Option<&Value>) -> bool {
        matches!(value, Some(Value::Bool(_)))
    }

    /// `z.number()`: finite.
    fn number(value: Option<&Value>) -> bool {
        value.and_then(Value::as_f64).is_some_and(f64::is_finite)
    }

    /// `z.number().int().min(least)`: a safe integer no smaller.
    fn int_from(value: Option<&Value>, least: f64) -> bool {
        value.and_then(Value::as_f64).is_some_and(|number| {
            number.fract() == 0.0 && number.abs() <= MAX_SAFE && number >= least
        })
    }

    /// `z.number().int().min(low).max(high)`.
    fn int_between(value: Option<&Value>, low: f64, high: f64) -> bool {
        int_from(value, low)
            && value
                .and_then(Value::as_f64)
                .is_some_and(|number| number <= high)
    }

    fn one_of(value: Option<&Value>, options: &[&str]) -> bool {
        value
            .and_then(Value::as_str)
            .is_some_and(|text| options.contains(&text))
    }

    /// `.optional()`: absent, or what `check` accepts.
    fn optional(value: Option<&Value>, check: impl FnOnce(Option<&Value>) -> bool) -> bool {
        value.is_none() || check(value)
    }

    /// `.nullable()`: `null`, or what `check` accepts. Absent is refused.
    fn nullable(value: Option<&Value>, check: impl FnOnce(Option<&Value>) -> bool) -> bool {
        matches!(value, Some(Value::Null)) || check(value)
    }

    /// `z.array(item)`.
    fn array(value: Option<&Value>, item: impl Fn(&Value) -> bool) -> bool {
        matches!(value, Some(Value::Array(items)) if items.iter().all(item))
    }

    /// `z.array(item).min(1)`.
    fn array_min_one(value: Option<&Value>, item: impl Fn(&Value) -> bool) -> bool {
        matches!(value, Some(Value::Array(items)) if !items.is_empty() && items.iter().all(item))
    }

    /// `z.array(item).default([])`.
    fn array_or_absent(value: Option<&Value>, item: impl Fn(&Value) -> bool) -> bool {
        optional(value, |value| array(value, item))
    }

    fn object(value: &Value) -> Option<&Map<String, Value>> {
        value.as_object()
    }

    // ── AssistCardSchema ────────────────────────────────────────────

    /// `StepInputsSchema`: a record of strings, numbers and booleans.
    fn step_inputs(value: Option<&Value>) -> bool {
        matches!(value, Some(Value::Object(inputs)) if inputs.values().all(|input| {
            matches!(input, Value::String(_) | Value::Bool(_)) || number(Some(input))
        }))
    }

    /// `SpecFieldDraftSchema`.
    fn spec_field(value: &Value) -> bool {
        object(value).is_some_and(|field| {
            filled(field.get("name"))
                && one_of(
                    field.get("kind"),
                    &["string", "number", "boolean", "string list"],
                )
                && boolean(field.get("required"))
        })
    }

    /// `JobScheduleSchema`.
    fn schedule(value: Option<&Value>) -> bool {
        let Some(schedule) = value.and_then(Value::as_object) else {
            return false;
        };
        let hour = || int_between(schedule.get("hour"), 0.0, 23.0);
        let minute = || int_between(schedule.get("minute"), 0.0, 59.0);
        match schedule.get("kind").and_then(Value::as_str) {
            Some("daily") => hour() && minute(),
            Some("weekly") => int_between(schedule.get("weekday"), 0.0, 6.0) && hour() && minute(),
            Some("cron") => filled(schedule.get("expression")),
            _ => false,
        }
    }

    /// `WebhookMappingSchema`.
    fn mapping(value: Option<&Value>) -> bool {
        let Some(mapping) = value.and_then(Value::as_object) else {
            return false;
        };
        ["title", "body", "eventKey"].iter().all(|key| {
            matches!(
                mapping.get(*key),
                None | Some(Value::Null | Value::String(_))
            )
        }) && optional(
            mapping.get("spec"),
            |spec| matches!(spec, Some(Value::Object(spec)) if spec.values().all(Value::is_string)),
        )
    }

    /// `JobCardTriggerSchema`, and with `webhook` the edit's (`JobCardTriggerEditSchema`).
    fn job_trigger(value: Option<&Value>, webhook: bool) -> bool {
        let Some(trigger) = value.and_then(Value::as_object) else {
            return false;
        };
        match trigger.get("kind").and_then(Value::as_str) {
            Some("manual") => true,
            Some("schedule") => {
                schedule(trigger.get("schedule"))
                    && filled(trigger.get("timeZone"))
                    && nullable(trigger.get("catchUpWithinMinutes"), |value| {
                        int_from(value, 0.0)
                    })
            }
            Some("watch") => {
                filled(trigger.get("moduleId"))
                    && step_inputs(trigger.get("inputs"))
                    && int_from(trigger.get("everyMinutes"), 1.0)
                    && boolean(trigger.get("waitWhileOpen"))
            }
            Some("webhook") if webhook => mapping(trigger.get("mapping")),
            _ => false,
        }
    }

    /// `JobCardTemplateSchema`.
    fn job_template(value: Option<&Value>) -> bool {
        value.and_then(Value::as_object).is_some_and(|template| {
            filled(template.get("type"))
                && filled(template.get("title"))
                && nullable(template.get("body"), string)
        })
    }

    /// `CliToolsAssignCardSchema`, its refinements included.
    fn cli_tools_assign(card: &Map<String, Value>) -> bool {
        let add_ok = array(card.get("add"), |entry| {
            object(entry).is_some_and(|entry| {
                filled(entry.get("name"))
                    && filled(entry.get("command"))
                    && string(entry.get("description"))
            })
        });
        let agents_ok = array(card.get("agents"), |entry| {
            object(entry).is_some_and(|entry| {
                filled(entry.get("agentId"))
                    && array(entry.get("give"), |cli| filled(Some(cli)))
                    && array(entry.get("take"), |cli| filled(Some(cli)))
            })
        });
        if !(add_ok && agents_ok) {
            return false;
        }
        let list = |key: &str| {
            card.get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let add = list("add");
        let agents = list("agents");
        if add.is_empty() && agents.is_empty() {
            return false;
        }
        let mut commands: Vec<&str> = Vec::new();
        for entry in &add {
            let command = js_trim(entry["command"].as_str().unwrap_or_default());
            if commands.contains(&command) {
                return false;
            }
            commands.push(command);
        }
        let mut seen: Vec<&str> = Vec::new();
        for entry in &agents {
            let agent = entry["agentId"].as_str().unwrap_or_default();
            if seen.contains(&agent) {
                return false;
            }
            seen.push(agent);
            let names = |key: &str| -> Vec<&str> {
                entry[key]
                    .as_array()
                    .map(|items| items.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default()
            };
            let (give, take) = (names("give"), names("take"));
            if give.is_empty() && take.is_empty() {
                return false;
            }
            if take.iter().any(|cli| give.contains(cli)) {
                return false;
            }
            for list in [&give, &take] {
                let unique: std::collections::HashSet<&&str> = list.iter().collect();
                if unique.len() != list.len() {
                    return false;
                }
            }
        }
        true
    }

    /// `AssistCardSchema`: one of the kinds, each object held to its own fields.
    fn card(value: &Value) -> bool {
        let Some(card) = object(value) else {
            return false;
        };
        let get = |key: &str| card.get(key);
        match card.get("kind").and_then(Value::as_str) {
            Some(
                "pipelineExport" | "pipelineDelete" | "pipelineDiscardEdits" | "pipelineKeepMine",
            ) => filled(get("pipelineId")),
            Some("pipelineImport") => filled(get("attachmentId")),
            Some("pipelineWebhookUnattended") => {
                filled(get("pipelineId")) && boolean(get("unattended"))
            }
            Some("stepSecret" | "stepVariable") => {
                filled(get("stepId"))
                    && filled(get("name"))
                    && one_of(get("action"), &["set", "clear"])
            }
            Some("itemTypeCreate") => {
                filled(get("projectId"))
                    && filled(get("label"))
                    && filled(get("plural"))
                    && boolean(get("container"))
                    && array(get("fields"), spec_field)
            }
            Some("itemTypeUpdate") => {
                filled(get("itemTypeId"))
                    && nullable(get("label"), filled)
                    && nullable(get("plural"), filled)
                    && nullable(get("container"), boolean)
                    && nullable(get("fields"), |fields| array(fields, spec_field))
            }
            Some("itemTypeDelete") => filled(get("itemTypeId")),
            Some("jobCreate") => {
                filled(get("projectId"))
                    && filled(get("name"))
                    && job_trigger(get("trigger"), false)
                    && filled(get("pipelineId"))
                    && job_template(get("template"))
                    && nullable(get("budgetPerOccurrenceCents"), |value| {
                        int_from(value, 0.0)
                    })
                    && nullable(get("maxItemsPerHour"), |value| int_from(value, 1.0))
                    && nullable(get("runsOn"), |value| one_of(value, &["device", "server"]))
                    && (matches!(get("workspaceId"), None | Some(Value::Null))
                        || filled(get("workspaceId")))
            }
            Some("jobUpdate") => {
                let or_none = |value: Option<&Value>, least: f64| {
                    int_from(value, least) || value == Some(&Value::from("none"))
                };
                filled(get("jobId"))
                    && nullable(get("name"), filled)
                    && nullable(get("trigger"), |trigger| job_trigger(trigger, true))
                    && nullable(get("pipelineId"), filled)
                    && nullable(get("template"), job_template)
                    && nullable(get("budgetPerOccurrenceCents"), |value| or_none(value, 0.0))
                    && nullable(get("maxItemsPerHour"), |value| or_none(value, 1.0))
                    && nullable(get("runsOn"), |value| one_of(value, &["device", "server"]))
                    && (matches!(get("workspaceId"), None | Some(Value::Null))
                        || filled(get("workspaceId")))
            }
            Some("jobDelete") => filled(get("jobId")),
            Some("jobWebhook") => {
                filled(get("jobId")) && one_of(get("action"), &["regenerateSecret", "testEvent"])
            }
            Some("cliToolAdd") => {
                filled(get("name")) && filled(get("command")) && string(get("description"))
            }
            Some("cliToolAttach") => {
                filled(get("agentId")) && filled(get("cliToolId")) && boolean(get("attached"))
            }
            Some("cliToolsAssign") => cli_tools_assign(card),
            Some("trialPublish") => true,
            _ => false,
        }
    }

    // ── DiscussionProposalSchema ────────────────────────────────────

    /// `ItemKeySchema`: trimmed, not empty, and ending in `-` and digits.
    fn item_key(value: Option<&Value>) -> bool {
        let Some(Value::String(text)) = value else {
            return false;
        };
        let key = js_trim(text);
        let digits = key.bytes().rev().take_while(u8::is_ascii_digit).count();
        !key.is_empty() && digits > 0 && key[..key.len() - digits].ends_with('-')
    }

    /// `ItemPrioritySchema`.
    fn priority(value: Option<&Value>) -> bool {
        int_from(value, 0.0)
    }

    /// A repository-relative path: not empty, and no white space (`/^\S+$/`).
    fn touch(value: &Value) -> bool {
        matches!(value, Value::String(path) if !path.is_empty() && !path.chars().any(is_js_space))
    }

    /// `DependencyOnStorySchema`.
    fn dependency_on_story(value: &Value) -> bool {
        int_from(Some(value), 0.0)
            || object(value).is_some_and(|gate| {
                int_from(gate.get("story"), 0.0)
                    && one_of(gate.get("wait"), &["finished", "reached", "none"])
                    && optional(gate.get("step"), filled)
            })
    }

    /// `PlannedStorySchema`.
    fn planned_story(value: &Value) -> bool {
        object(value).is_some_and(|story| {
            filled(story.get("title"))
                && optional(story.get("repository"), string)
                && string(story.get("body"))
                && array_min_one(story.get("acceptance_criteria"), |criterion| {
                    filled(Some(criterion))
                })
                && array_or_absent(story.get("depends_on"), dependency_on_story)
                && array_or_absent(story.get("touches"), touch)
                && optional(story.get("base_branch"), string)
                && optional(story.get("existing_branch"), string)
                && optional(story.get("priority"), priority)
        })
    }

    /// The fields every single-item proposal shares (`attachable`).
    fn attachable(proposal: &Map<String, Value>) -> bool {
        optional(proposal.get("parent"), item_key)
            && optional(proposal.get("pipeline"), filled_trimmed)
            && filled(proposal.get("title"))
            && string(proposal.get("body"))
            && optional(proposal.get("priority"), priority)
            && optional(proposal.get("reference"), string)
            && optional(proposal.get("reviewers"), |reviewers| {
                array(reviewers, |reviewer| reviewer.is_string())
            })
    }

    /// `DiscussionProposalSchema`, refinements included.
    fn proposal(value: &Value) -> bool {
        let Some(proposal) = object(value) else {
            return false;
        };
        let get = |key: &str| proposal.get(key);
        match get("action").and_then(Value::as_str) {
            Some("new_feature") => {
                optional(get("pipeline"), filled_trimmed)
                    && filled(get("title"))
                    && filled(get("understanding"))
                    && array_or_absent(get("decisions"), |decision| {
                        object(decision).is_some_and(|decision| {
                            filled(decision.get("topic")) && filled(decision.get("decision"))
                        })
                    })
                    && optional(get("priority"), priority)
                    && optional(get("reference"), string)
                    && optional(get("reviewers"), |reviewers| {
                        array(reviewers, Value::is_string)
                    })
                    && array_min_one(get("stories"), planned_story)
            }
            Some("new_story") => {
                attachable(proposal)
                    && array_min_one(get("acceptance_criteria"), |criterion| {
                        filled(Some(criterion))
                    })
                    && array_or_absent(get("depends_on"), |key| item_key(Some(key)))
                    && array_or_absent(get("touches"), touch)
                    && optional(get("repository"), string)
                    && optional(get("base_branch"), string)
                    && optional(get("existing_branch"), string)
            }
            Some("new_bug") => {
                attachable(proposal)
                    && ["steps_to_reproduce", "expected", "actual", "environment"]
                        .iter()
                        .all(|key| filled(get(key)))
                    && array_or_absent(get("acceptance_criteria"), |criterion| {
                        filled(Some(criterion))
                    })
                    && optional(get("repository"), string)
            }
            Some("amend") => {
                let fields_ok = item_key(get("item"))
                    && filled(get("why"))
                    && optional(get("title"), filled)
                    && optional(get("body"), string)
                    && optional(get("acceptance_criteria"), |criteria| {
                        array_min_one(criteria, |criterion| filled(Some(criterion)))
                    })
                    && optional(get("priority"), priority);
                fields_ok
                    && ["title", "body", "acceptance_criteria", "priority"]
                        .iter()
                        .any(|key| proposal.contains_key(*key))
            }
            Some("reorder") => {
                let keys = |key: &str| array_or_absent(get(key), |entry| item_key(Some(entry)));
                let length = |key: &str| get(key).and_then(Value::as_array).map_or(0, Vec::len);
                item_key(get("item"))
                    && keys("add_depends_on")
                    && keys("remove_depends_on")
                    && filled(get("why"))
                    && (length("add_depends_on") > 0 || length("remove_depends_on") > 0)
            }
            _ => false,
        }
    }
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
