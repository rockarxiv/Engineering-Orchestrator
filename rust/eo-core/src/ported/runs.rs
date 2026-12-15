//! The pure reads of one route group, answered in Rust from the backend's database
//! (`src/ported/PORTING.md`). The candidates: Runs and the work around them: `runs:list`, `runs:summary`, `runs:listEvents`, `debug:runs`, `jobs:list`, `jobs:get`, `worktrees:list`.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]; a candidate that
//! turns out to write, or to need what only the backend holds, stays with the backend.
//!
//! Ported:
//!
//! - `runs:list`: `ipc/runAnalysis.ts` (`listRuns`) over `listRunRecords`
//!   (`db/repos/runAnalysisRepo.ts`): the runs and the side calls the filters match, in one
//!   order. Reads `runs`, `items`, `run_events` and `side_calls`.
//! - `runs:listEvents`: `listRunEventsPage` (`ipc/domainQueries.ts`): a page of one run's
//!   `run_events`, which it only reads (invariant 3).
//! - `debug:runs`: `listDebugAgents` (`ipc/debugCommands.ts`): the active project
//!   (`activeProjectId`: `projects` and the `ui.activeProjectId` setting), every agent, and each
//!   agent's newest recorded runs (`runsRepo.ts`) through `runView`. Every run it lists has an
//!   agent, so `runActionName` never takes its module branch and reads nothing more.
//!
//! Left with the backend:
//!
//! - `runs:summary`: its `day` grouping is the machine's local calendar day
//!   (`formatDateKey`, `new Date(ms).getDate()`), which needs the system's time zone rules, and
//!   its groups are ordered by `localeCompare(…, "en", { numeric: true })`, ICU's collation.
//!   The shell has neither (no time zone or collation crate), and a channel is ported whole.
//! - `jobs:list` and `jobs:get`: each job's `nextRunAt` is the schedule's next occurrence after
//!   `Date.now()`, in the trigger's IANA time zone (`jobSummary`, `nextRunAt`). The answer
//!   depends on the clock and on time zone rules the shell does not hold.
//! - `worktrees:list`: lists the worktrees on disk through git (`listHeldWorktrees`), with their
//!   sizes, and derives the branch prefix (`branchPrefix`) — the file system and another process.
//!
//! What a handler would answer by throwing (a JSON column that is not JSON, a value of the wrong
//! type that fails the response schema) is an error here too, in the packaged build's words
//! (`super::answer`).

use std::cmp::Ordering;
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::store::Store;
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 3] = ["runs:list", "runs:listEvents", "debug:runs"];

pub fn register(router: Router, store: Arc<Store>) -> Router {
    let list = Arc::clone(&store);
    let events = Arc::clone(&store);
    router
        .with("runs:list", move |request: Request| -> Answer {
            super::answer(&request, check_filters, |filters| {
                list_runs(&list, &filters)
            })
        })
        .with("runs:listEvents", move |request: Request| -> Answer {
            super::answer(&request, check_events_page, |page| {
                list_run_events(&events, &page)
            })
        })
        .with("debug:runs", move |request: Request| -> Answer {
            super::answer_void(&request, || debug_runs(&store))
        })
}

// ---------------------------------------------------------------------------------------------
// The payloads, checked as zod checks them.

/// `Number.MAX_SAFE_INTEGER`, the bound zod's `.int()` holds a number to.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// A check after `.int()`: `.nonnegative()`, `.positive()`, `.max(n)`.
enum Bound {
    NonNegative,
    Positive,
    AtMost(i64),
}

/// The payload as an object, or zod's refusal of it.
fn object(payload: Option<&Value>) -> Result<&Map<String, Value>, Vec<String>> {
    match payload {
        Some(Value::Object(map)) => Ok(map),
        other => Err(vec![format!(
            "Invalid input: expected object, received {}",
            super::received(other)
        )]),
    }
}

/// `z.string()`, then `.min(1)` when `non_empty`. `None` is a refusal, recorded in `issues`.
fn string(value: Option<&Value>, non_empty: bool, issues: &mut Vec<String>) -> Option<String> {
    match value {
        Some(Value::String(text)) => {
            if non_empty && text.is_empty() {
                issues.push("Too small: expected string to have >=1 characters".into());
                None
            } else {
                Some(text.clone())
            }
        }
        other => {
            issues.push(format!(
                "Invalid input: expected string, received {}",
                super::received(other)
            ));
            // zod's length check runs after a refusal of the type all the same, on anything
            // with a `length` (`_whenHasLength`), and compares it as JavaScript's `>=` does.
            if non_empty {
                match other {
                    Some(Value::Array(values)) if values.is_empty() => {
                        issues.push("Too small: expected array to have >=1 items".into());
                    }
                    // `NaN >= 1` is false, as every comparison with it is.
                    Some(Value::Object(map))
                        if map.get("length").is_some_and(|length| {
                            js_to_number(length)
                                .partial_cmp(&1.0)
                                .is_none_or(Ordering::is_lt)
                        }) =>
                    {
                        issues.push("Too small: expected unknown to be >=1".into());
                    }
                    _ => {}
                }
            }
            None
        }
    }
}

/// JavaScript's `ToNumber` of a parsed JSON value, as a relational comparison applies it.
fn js_to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        Value::Number(number) => number.as_f64().unwrap_or(f64::NAN),
        Value::String(text) => string_to_number(text),
        // An array becomes its `join(",")`: empty is "", one element is that element's string.
        Value::Array(values) => match values.as_slice() {
            [] | [Value::Null] => 0.0,
            [Value::Bool(_) | Value::Object(_)] => f64::NAN,
            [only] => js_to_number(only),
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

/// `StringToNumber`: blank is 0, otherwise a decimal literal, `Infinity`, or `0x`/`0o`/`0b`.
fn string_to_number(text: &str) -> f64 {
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if text.is_empty() {
        return 0.0;
    }
    let radix = |prefix: &[&str], radix: u32| {
        prefix
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix))
            .map(|digits| {
                if digits.is_empty() {
                    return f64::NAN;
                }
                digits
                    .chars()
                    .try_fold(0.0, |sum: f64, digit| {
                        digit
                            .to_digit(radix)
                            .map(|digit| sum * f64::from(radix) + f64::from(digit))
                    })
                    .unwrap_or(f64::NAN)
            })
    };
    if let Some(value) = radix(&["0x", "0X"], 16)
        .or_else(|| radix(&["0o", "0O"], 8))
        .or_else(|| radix(&["0b", "0B"], 2))
    {
        return value;
    }
    match text {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let decimal = text
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'));
    if decimal {
        text.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// `z.number().int()` and its bounds, in zod's order: a value that is not a whole number stops
/// there; every bound after it is checked.
fn int(value: Option<&Value>, bounds: &[Bound], issues: &mut Vec<String>) -> Option<i64> {
    let Some(Value::Number(number)) = value else {
        issues.push(format!(
            "Invalid input: expected number, received {}",
            super::received(value)
        ));
        return None;
    };
    let Some(x) = number
        .as_f64()
        .filter(|x| x.is_finite() && x.fract() == 0.0)
    else {
        issues.push("Invalid input: expected int, received number".into());
        return None;
    };
    let before = issues.len();
    if x > MAX_SAFE {
        issues.push("Too big: expected int to be <=9007199254740991".into());
    }
    if x < -MAX_SAFE {
        issues.push("Too small: expected int to be >=-9007199254740991".into());
    }
    for bound in bounds {
        match bound {
            Bound::NonNegative if x < 0.0 => {
                issues.push("Too small: expected number to be >=0".into());
            }
            Bound::Positive if x <= 0.0 => {
                issues.push("Too small: expected number to be >0".into());
            }
            Bound::AtMost(most) if x > *most as f64 => {
                issues.push(format!("Too big: expected number to be <={most}"));
            }
            _ => {}
        }
    }
    // Within the safe range, so exact.
    (issues.len() == before).then_some(x as i64)
}

/// `RunFiltersSchema` (`packages/core/src/ipc.ts`).
#[derive(Default)]
struct Filters {
    item_id: Option<String>,
    project_id: Option<String>,
    action: Option<String>,
    backend: Option<String>,
    status: Option<String>,
    thread_id: Option<String>,
    started_since: Option<i64>,
    started_until: Option<i64>,
}

fn check_filters(payload: Option<&Value>) -> Result<Filters, Vec<String>> {
    let map = object(payload)?;
    let mut issues = Vec::new();
    // `z.string().min(1).optional()`.
    let field = |key: &str, issues: &mut Vec<String>| {
        map.get(key)
            .and_then(|value| string(Some(value), true, issues))
    };
    let item_id = field("itemId", &mut issues);
    let project_id = field("projectId", &mut issues);
    let action = field("action", &mut issues);
    let backend = field("backend", &mut issues);
    let status = field("status", &mut issues);
    let thread_id = field("threadId", &mut issues);
    let started_since = map
        .get("startedSince")
        .and_then(|value| int(Some(value), &[Bound::NonNegative], &mut issues));
    let started_until = map
        .get("startedUntil")
        .and_then(|value| int(Some(value), &[Bound::NonNegative], &mut issues));
    if !issues.is_empty() {
        return Err(issues);
    }
    Ok(Filters {
        item_id,
        project_id,
        action,
        backend,
        status,
        thread_id,
        started_since,
        started_until,
    })
}

/// The `runs:listEvents` payload, its defaults filled in.
struct EventsPage {
    run_id: String,
    from_seq: i64,
    limit: i64,
}

fn check_events_page(payload: Option<&Value>) -> Result<EventsPage, Vec<String>> {
    let map = object(payload)?;
    let mut issues = Vec::new();
    let run_id = string(map.get("runId"), false, &mut issues);
    let from_seq = match map.get("fromSeq") {
        None => Some(0),
        Some(value) => int(Some(value), &[Bound::NonNegative], &mut issues),
    };
    let limit = match map.get("limit") {
        None => Some(200),
        Some(value) => int(
            Some(value),
            &[Bound::Positive, Bound::AtMost(1000)],
            &mut issues,
        ),
    };
    match (run_id, from_seq, limit) {
        (Some(run_id), Some(from_seq), Some(limit)) if issues.is_empty() => Ok(EventsPage {
            run_id,
            from_seq,
            limit,
        }),
        _ => Err(issues),
    }
}

// ---------------------------------------------------------------------------------------------
// Values as the backend's JavaScript holds them.

/// A number as JavaScript has it and `JSON.stringify` writes it: a double, a whole one written
/// without a fraction, `-0` as `0`, and what JSON cannot hold as `null`.
fn js_number(x: f64) -> Value {
    if x == 0.0 {
        return Value::from(0u64);
    }
    if x.fract() == 0.0
        && x.abs() < 1e21
        && let Ok(number) = format!("{x}").parse::<serde_json::Number>()
    {
        return Value::Number(number);
    }
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// Every number in a parsed JSON value, as `JSON.parse` would have held it.
fn js_numbers(value: Value) -> Value {
    match value {
        Value::Number(number) => js_number(number.as_f64().unwrap_or(f64::NAN)),
        Value::Array(values) => Value::Array(values.into_iter().map(js_numbers).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| (key, js_numbers(value)))
                .collect(),
        ),
        other => other,
    }
}

/// JavaScript's truthiness of a parsed JSON value.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// JavaScript's `<` on strings: by UTF-16 code unit.
fn js_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// A column the response schema holds to `z.number()`: better-sqlite3 hands an integer over as
/// a double. Anything but a number fails the schema.
fn number(value: &Sql) -> Result<Option<f64>, String> {
    match value {
        Sql::Null => Ok(None),
        Sql::Integer(integer) => Ok(Some(*integer as f64)),
        Sql::Real(real) => Ok(Some(*real)),
        Sql::Text(_) | Sql::Blob(_) => Err(format!("{value:?} is not a number")),
    }
}

/// [`number`], where `null` fails the schema too.
fn number_required(value: &Sql) -> Result<f64, String> {
    number(value)?.ok_or_else(|| "a required number is null".to_string())
}

/// A column the response schema holds to `z.string()`.
fn text(value: &Sql) -> Result<Option<String>, String> {
    match value {
        Sql::Null => Ok(None),
        Sql::Text(text) => Ok(Some(text.clone())),
        Sql::Integer(_) | Sql::Real(_) | Sql::Blob(_) => Err(format!("{value:?} is not a string")),
    }
}

/// [`text`], where `null` fails the schema too.
fn text_required(value: &Sql) -> Result<String, String> {
    text(value)?.ok_or_else(|| "a required string is null".to_string())
}

fn optional_number(value: Option<f64>) -> Value {
    value.map_or(Value::Null, js_number)
}

fn optional_text(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::String)
}

/// A drizzle `json` column: `JSON.parse` of its text, `null` for SQL `NULL`. Text that is not
/// JSON throws in the backend, and fails the read here.
fn json_column(value: &Sql) -> Result<Option<Value>, String> {
    match value {
        Sql::Null => Ok(None),
        Sql::Text(text) => serde_json::from_str(text)
            .map(|parsed| Some(js_numbers(parsed)))
            .map_err(|error| format!("a JSON column: {error}")),
        Sql::Integer(_) | Sql::Real(_) | Sql::Blob(_) => {
            Err(format!("a JSON column holds {value:?}"))
        }
    }
}

/// Where the run reads are made: the shell's read-only store, or a connection the core's store
/// lends (`runs:summary`, W8 C2).
pub(crate) trait Reads {
    /// Every row `sql` answers, each column as SQLite holds it.
    fn rows(&self, sql: &str, params: &[Sql]) -> Result<Vec<Vec<Sql>>, String>;
}

impl Reads for Store {
    fn rows(&self, sql: &str, params: &[Sql]) -> Result<Vec<Vec<Sql>>, String> {
        self.read(|connection| rows_on(connection, sql, params))
    }
}

impl Reads for rusqlite::Connection {
    fn rows(&self, sql: &str, params: &[Sql]) -> Result<Vec<Vec<Sql>>, String> {
        rows_on(self, sql, params).map_err(|error| error.to_string())
    }
}

fn rows_on(
    connection: &rusqlite::Connection,
    sql: &str,
    params: &[Sql],
) -> rusqlite::Result<Vec<Vec<Sql>>> {
    let mut statement = connection.prepare(sql)?;
    let width = statement.column_count();
    let mapped = statement.query_map(rusqlite::params_from_iter(params.iter()), |row| {
        (0..width)
            .map(|index| row.get::<_, Sql>(index))
            .collect::<rusqlite::Result<Vec<_>>>()
    })?;
    mapped.collect()
}

/// Every row `sql` answers, each column as SQLite holds it.
fn rows(store: &dyn Reads, sql: &str, params: &[Sql]) -> Result<Vec<Vec<Sql>>, String> {
    store.rows(sql, params)
}

/// Column `index` of a row this file's own statement shaped.
fn at(row: &[Sql], index: usize) -> &Sql {
    row.get(index).unwrap_or(&Sql::Null)
}

// ---------------------------------------------------------------------------------------------
// runs:list

/// `SIDE_CALL_ACTION_PREFIX`.
const SIDE_CALL_ACTION_PREFIX: &str = "side_call:";
/// `MICROCENTS_PER_CENT`.
const MICROCENTS_PER_CENT: f64 = 1_000_000.0;

/// `runAnalysisRepo.ts`'s `verdictOf`, `modelOf`, `backendOf` and `memoryCountOf`, as drizzle
/// writes them.
const VERDICT_OF: &str = "case when json_valid(runs.result) then (
  case when json_type(runs.result, '$.parsed') is not null
    then (case when json_type(runs.result, '$.parsed.verdict') = 'text' then json_extract(runs.result, '$.parsed.verdict') end)
    else (case when json_type(runs.result, '$.verdict') = 'text' then json_extract(runs.result, '$.verdict') end)
  end) end";
const MODEL_OF: &str = "(select json_extract(run_events.payload, '$.model') from run_events
  where run_events.run_id = runs.id and run_events.type IN ('thread_started', 'usage')
    and json_valid(run_events.payload) and json_type(run_events.payload, '$.model') = 'text'
  order by run_events.seq desc limit 1)";
const BACKEND_OF: &str =
    "case when runs.provider in ('builtin', 'module') then null else runs.provider end";

fn memory_count_of(kind: &str) -> String {
    format!(
        "(select count(distinct given.value) from run_events e
    join json_each(e.payload, '$.entryIds') given
    where e.run_id = runs.id and e.type = '{kind}')"
    )
}

/// One record and what `listRunRecords` orders it by.
struct Record {
    id: String,
    started_at: Option<f64>,
    value: Value,
}

fn list_runs(store: &Store, filters: &Filters) -> Result<Value, String> {
    Ok(json!({ "runs": run_record_values(store, filters)? }))
}

/// `listRunRecords(db, filters)`: newest first, a run not yet started last.
fn run_record_values(store: &dyn Reads, filters: &Filters) -> Result<Vec<Value>, String> {
    let mut records = run_records(store, filters)?;
    records.extend(side_call_records(store, filters)?);
    // Newest first, a run not yet started last, and by id within one millisecond.
    records.sort_by(|a, b| match (a.started_at, b.started_at) {
        (x, y) if x == y => js_cmp(&b.id, &a.id),
        (None, _) => Ordering::Greater,
        (_, None) => Ordering::Less,
        (Some(x), Some(y)) => y.partial_cmp(&x).unwrap_or(Ordering::Equal),
    });
    Ok(records.into_iter().map(|record| record.value).collect())
}

/// `runTerms`: the statement's conditions and what is bound to them.
fn run_terms(filters: &Filters) -> (Vec<String>, Vec<Sql>) {
    let mut terms = vec!["items.preview_at is null".to_string()];
    let mut params = Vec::new();
    let mut term = |condition: String, value: Sql| {
        params.push(value);
        terms.push(format!("{condition} ?{}", params.len()));
    };
    if let Some(item_id) = &filters.item_id {
        term("runs.item_id =".into(), Sql::Text(item_id.clone()));
    }
    if let Some(project_id) = &filters.project_id {
        term("items.project_id =".into(), Sql::Text(project_id.clone()));
    }
    if let Some(action) = &filters.action {
        term("runs.action =".into(), Sql::Text(action.clone()));
    }
    if let Some(backend) = &filters.backend {
        term(format!("({BACKEND_OF}) ="), Sql::Text(backend.clone()));
    }
    if let Some(status) = &filters.status {
        term("runs.status =".into(), Sql::Text(status.clone()));
    }
    if let Some(thread_id) = &filters.thread_id {
        term("runs.thread_id =".into(), Sql::Text(thread_id.clone()));
    }
    if let Some(since) = filters.started_since {
        term("runs.started_at >=".into(), Sql::Integer(since));
    }
    if let Some(until) = filters.started_until {
        term("runs.started_at <".into(), Sql::Integer(until));
    }
    (terms, params)
}

fn run_records(store: &dyn Reads, filters: &Filters) -> Result<Vec<Record>, String> {
    let (terms, params) = run_terms(filters);
    let sql = format!(
        "SELECT runs.id, runs.item_id, items.key, items.project_id, runs.action, {BACKEND_OF}, {MODEL_OF},
           runs.status, runs.started_at, runs.ended_at, runs.tokens_in, runs.tokens_out,
           runs.cache_read_tokens, runs.cache_write_tokens, runs.cost_cents, runs.turns,
           runs.turns_scope, runs.attempt, runs.thread_id, runs.interruption, {VERDICT_OF}, {}, {}
         FROM runs INNER JOIN items ON items.id = runs.item_id
         WHERE {}",
        memory_count_of("memory_delivered"),
        memory_count_of("memory_used"),
        terms.join(" AND "),
    );
    rows(store, &sql, &params)?
        .iter()
        .map(|row| run_record(row))
        .collect()
}

fn run_record(row: &[Sql]) -> Result<Record, String> {
    let id = text_required(at(row, 0))?;
    let started_at = number(at(row, 8))?;
    let ended_at = number(at(row, 9))?;
    let cost_cents = number(at(row, 14))?;
    let turns_scope = match at(row, 16) {
        Sql::Text(scope) if scope == "turn" || scope == "session" => Value::String(scope.clone()),
        _ => Value::Null,
    };
    let string_or_null = |value: &Sql| match value {
        Sql::Text(text) => Value::String(text.clone()),
        _ => Value::Null,
    };
    let count =
        |value: &Sql| -> Result<Value, String> { Ok(js_number(number(value)?.unwrap_or(0.0))) };
    let value = json!({
        "id": id,
        "kind": "run",
        "itemId": text_required(at(row, 1))?,
        "itemKey": optional_text(text(at(row, 2))?),
        "projectId": optional_text(text(at(row, 3))?),
        "action": text_required(at(row, 4))?,
        "backend": optional_text(text(at(row, 5))?),
        "model": string_or_null(at(row, 6)),
        "status": text_required(at(row, 7))?,
        "startedAt": optional_number(started_at),
        "endedAt": optional_number(ended_at),
        "durationMs": optional_number(duration_of(started_at, ended_at)),
        "tokensIn": optional_number(number(at(row, 10))?),
        "tokensOut": optional_number(number(at(row, 11))?),
        "cacheReadTokens": optional_number(number(at(row, 12))?),
        "cacheWriteTokens": optional_number(number(at(row, 13))?),
        "costCents": optional_number(cost_cents),
        "costMicrocents": optional_number(cost_cents.map(|cents| cents * MICROCENTS_PER_CENT)),
        "turns": optional_number(number(at(row, 15))?),
        "turnsScope": turns_scope,
        "attempt": optional_number(number(at(row, 17))?),
        "threadId": optional_text(text(at(row, 18))?),
        "interruption": optional_text(text(at(row, 19))?),
        "verdict": string_or_null(at(row, 20)),
        "memoryDelivered": count(at(row, 21))?,
        "memoryUsed": count(at(row, 22))?,
        "forkMode": null,
        "forkFallbackReason": null,
    });
    Ok(Record {
        id,
        started_at,
        value,
    })
}

/// `durationOf`.
fn duration_of(started_at: Option<f64>, ended_at: Option<f64>) -> Option<f64> {
    Some((ended_at? - started_at?).max(0.0))
}

/// `sideCallTerms`, or `None` where the filters leave no side call in.
fn side_call_terms(filters: &Filters) -> Option<(Vec<String>, Vec<Sql>)> {
    if filters.thread_id.is_some() {
        return None;
    }
    let purpose = match &filters.action {
        Some(action) => Some(action.strip_prefix(SIDE_CALL_ACTION_PREFIX)?.to_string()),
        None => None,
    };
    let mut terms = vec!["(side_calls.item_id is null or items.preview_at is null)".to_string()];
    let mut params = Vec::new();
    let mut term = |condition: &str, value: Sql| {
        params.push(value);
        terms.push(format!("{condition} ?{}", params.len()));
    };
    if let Some(item_id) = &filters.item_id {
        term("side_calls.item_id =", Sql::Text(item_id.clone()));
    }
    if let Some(project_id) = &filters.project_id {
        term("side_calls.project_id =", Sql::Text(project_id.clone()));
    }
    if let Some(purpose) = purpose {
        term("side_calls.purpose =", Sql::Text(purpose));
    }
    if let Some(backend) = &filters.backend {
        term("side_calls.backend =", Sql::Text(backend.clone()));
    }
    if let Some(status) = &filters.status {
        term("side_calls.outcome =", Sql::Text(status.clone()));
    }
    if let Some(since) = filters.started_since {
        term("side_calls.started_at >=", Sql::Integer(since));
    }
    if let Some(until) = filters.started_until {
        term("side_calls.started_at <", Sql::Integer(until));
    }
    Some((terms, params))
}

fn side_call_records(store: &dyn Reads, filters: &Filters) -> Result<Vec<Record>, String> {
    let Some((terms, params)) = side_call_terms(filters) else {
        return Ok(Vec::new());
    };
    let sql = format!(
        "SELECT side_calls.id, side_calls.item_id, items.key, side_calls.project_id, side_calls.purpose,
           side_calls.backend, side_calls.model, side_calls.outcome, side_calls.started_at,
           side_calls.duration_ms, side_calls.tokens_in, side_calls.tokens_out,
           side_calls.cost_microcents, side_calls.cache_read_tokens, side_calls.cache_write_tokens,
           side_calls.fork_mode, side_calls.fork_fallback_reason
         FROM side_calls LEFT JOIN items ON items.id = side_calls.item_id
         WHERE {}",
        terms.join(" AND "),
    );
    rows(store, &sql, &params)?
        .iter()
        .map(|row| side_call_record(row))
        .collect()
}

fn side_call_record(row: &[Sql]) -> Result<Record, String> {
    let id = text_required(at(row, 0))?;
    let started_at = number_required(at(row, 8))?;
    let duration_ms = number_required(at(row, 9))?;
    let microcents = number_required(at(row, 12))?;
    let fork_mode = match at(row, 15) {
        Sql::Text(mode) if ["sample", "prediction", "plain"].contains(&mode.as_str()) => {
            Value::String(mode.clone())
        }
        _ => Value::Null,
    };
    let value = json!({
        "id": id,
        "kind": "side_call",
        "itemId": optional_text(text(at(row, 1))?),
        "itemKey": optional_text(text(at(row, 2))?),
        "projectId": optional_text(text(at(row, 3))?),
        "action": format!("{SIDE_CALL_ACTION_PREFIX}{}", text_required(at(row, 4))?),
        "backend": optional_text(text(at(row, 5))?),
        "model": optional_text(text(at(row, 6))?),
        "status": text_required(at(row, 7))?,
        "startedAt": js_number(started_at),
        "endedAt": js_number(started_at + duration_ms),
        "durationMs": js_number(duration_ms),
        "tokensIn": optional_number(number(at(row, 10))?),
        "tokensOut": optional_number(number(at(row, 11))?),
        "cacheReadTokens": optional_number(number(at(row, 13))?),
        "cacheWriteTokens": optional_number(number(at(row, 14))?),
        "costCents": js_number(math_round(microcents / MICROCENTS_PER_CENT)),
        "costMicrocents": js_number(microcents),
        "turns": null,
        "turnsScope": null,
        "attempt": null,
        "threadId": null,
        "interruption": null,
        "verdict": null,
        "memoryDelivered": null,
        "memoryUsed": null,
        "forkMode": fork_mode,
        "forkFallbackReason": optional_text(text(at(row, 16))?),
    });
    Ok(Record {
        id,
        started_at: Some(started_at),
        value,
    })
}

/// JavaScript's `Math.round`: halves toward positive infinity.
fn math_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

// ---------------------------------------------------------------------------------------------
// runs:listEvents

fn list_run_events(store: &Store, page: &EventsPage) -> Result<Value, String> {
    // One extra: its presence is how the backend knows there is more.
    let found = rows(
        store,
        "SELECT seq, ts, type, payload FROM run_events
         WHERE run_id = ?1 AND seq >= ?2 ORDER BY seq LIMIT ?3",
        &[
            Sql::Text(page.run_id.clone()),
            Sql::Integer(page.from_seq),
            Sql::Integer(page.limit + 1),
        ],
    )?;
    let has_more = found.len() as i64 > page.limit;
    let mut events = Vec::new();
    let mut last_seq = None;
    for row in found
        .iter()
        .take(usize::try_from(page.limit).unwrap_or(usize::MAX))
    {
        let seq = number_required(at(row, 0))?;
        last_seq = Some(seq);
        events.push(json!({
            "seq": js_number(seq),
            "ts": js_number(number_required(at(row, 1))?),
            "type": text_required(at(row, 2))?,
            "payload": json_column(at(row, 3))?.unwrap_or(Value::Null),
        }));
    }
    let total = rows(
        store,
        "SELECT count(*) FROM run_events WHERE run_id = ?1",
        &[Sql::Text(page.run_id.clone())],
    )?;
    let total = match total.first() {
        Some(row) => number(at(row, 0))?.unwrap_or(0.0),
        None => 0.0,
    };
    let next_seq = match last_seq {
        Some(seq) if has_more => js_number(seq + 1.0),
        _ => Value::Null,
    };
    Ok(json!({ "events": events, "nextSeq": next_seq, "total": js_number(total) }))
}

// ---------------------------------------------------------------------------------------------
// debug:runs

/// `ACTIVE_PROJECT_KEY`.
const ACTIVE_PROJECT_KEY: &str = "ui.activeProjectId";
/// `RUNS_PER_AGENT`.
const RUNS_PER_AGENT: i64 = 50;
/// `hasRecordedSend`, with `DEBUG_SENT_EVENT` as the literal the partial index is written for.
const HAS_RECORDED_SEND: &str = "exists (select 1 from run_events where run_events.run_id = runs.id and run_events.type = 'debug_sent')";

/// `activeProjectId`: the stored project while it exists and is not archived, else the oldest
/// one that is not; `None` when every project is archived or there are none.
fn active_project_id(store: &Store) -> Result<Option<String>, String> {
    let open = rows(
        store,
        "SELECT id, archived_at FROM projects ORDER BY created_at ASC",
        &[],
    )?
    .iter()
    .filter(|row| matches!(at(row, 1), Sql::Null))
    .map(|row| text_required(at(row, 0)))
    .collect::<Result<Vec<_>, _>>()?;
    let Some(first) = open.first() else {
        return Ok(None);
    };
    let stored = store.setting(ACTIVE_PROJECT_KEY)?;
    Ok(Some(match stored {
        Some(Value::String(id)) if open.contains(&id) => id,
        _ => first.clone(),
    }))
}

/// `onItemsOfProject`.
fn on_items_of_project(project_id: &Option<String>, params: &mut Vec<Sql>) -> String {
    match project_id {
        None => "items.project_id is null".into(),
        Some(id) => {
            params.push(Sql::Text(id.clone()));
            format!("items.project_id = ?{}", params.len())
        }
    }
}

/// An agent as a tab names it.
struct AgentName {
    name: String,
    role: String,
    provider: String,
}

/// One agent's tab before its runs are read.
struct Tab {
    agent_id: String,
    runs: f64,
    newest_run_id: String,
    live: bool,
}

fn debug_runs(store: &Store) -> Result<Value, String> {
    let project_id = active_project_id(store)?;

    // `listAgents`: every row, archived ones included, each mapped whole (its config parsed).
    let mut agents = std::collections::HashMap::new();
    for row in rows(
        store,
        "SELECT id, name, role, provider, config FROM agents",
        &[],
    )? {
        json_column(at(&row, 4))?;
        agents.insert(
            text_required(at(&row, 0))?,
            AgentName {
                name: text_required(at(&row, 1))?,
                role: text_required(at(&row, 2))?,
                provider: text_required(at(&row, 3))?,
            },
        );
    }

    // `listAgentsWithRecordedRunsOnProject`.
    let mut params = Vec::new();
    let project = on_items_of_project(&project_id, &mut params);
    let mut tabs = rows(
        store,
        &format!(
            "SELECT runs.agent_id, count(*), max(runs.id),
               max(case when runs.status in ('queued', 'running') then 1 else 0 end)
             FROM runs INNER JOIN items ON items.id = runs.item_id
             WHERE {project} AND runs.agent_id is not null AND {HAS_RECORDED_SEND}
             GROUP BY runs.agent_id"
        ),
        &params,
    )?
    .iter()
    .map(|row| {
        Ok(Tab {
            agent_id: text_required(at(row, 0))?,
            runs: number_required(at(row, 1))?,
            newest_run_id: text_required(at(row, 2))?,
            live: number(at(row, 3))? == Some(1.0),
        })
    })
    .collect::<Result<Vec<_>, String>>()?;
    // Live first; within each half, the newest run first.
    tabs.sort_by(|a, b| {
        b.live
            .cmp(&a.live)
            .then_with(|| js_cmp(&b.newest_run_id, &a.newest_run_id))
    });

    let mut answer = Vec::new();
    for tab in tabs {
        let agent = agents.get(&tab.agent_id);
        let name = agent.map_or("unknown agent", |agent| agent.name.as_str());
        let runs = recent_recorded_runs(store, &project_id, &tab.agent_id, name)?;
        answer.push(json!({
            "agentId": tab.agent_id,
            "name": name,
            "role": agent.map_or("", |agent| agent.role.as_str()),
            "provider": agent.map_or("", |agent| agent.provider.as_str()),
            "live": tab.live,
            "totalRuns": js_number(tab.runs),
            "runs": runs,
        }));
    }
    Ok(json!({ "agents": answer }))
}

/// `listRecentRecordedRunsOfAgentOnProject`, each run through `runView` and `DebugRunSchema`.
fn recent_recorded_runs(
    store: &Store,
    project_id: &Option<String>,
    agent_id: &str,
    agent_name: &str,
) -> Result<Vec<Value>, String> {
    let mut params = Vec::new();
    let project = on_items_of_project(project_id, &mut params);
    params.push(Sql::Text(agent_id.to_string()));
    let agent = params.len();
    params.push(Sql::Integer(RUNS_PER_AGENT));
    let limit = params.len();
    rows(
        store,
        &format!(
            "SELECT runs.id, runs.agent_id, runs.action, runs.status, runs.attempt, runs.thread_id,
               runs.error, runs.tokens_in, runs.tokens_out, runs.cache_read_tokens,
               runs.cache_write_tokens, runs.turns, runs.turns_scope, runs.cost_cents,
               runs.started_at, runs.ended_at, runs.verification, runs.checks, runs.result,
               runs.dispatched_in, runs.item_id, runs.provider, runs.cwd, items.key, items.title
             FROM runs INNER JOIN items ON items.id = runs.item_id
             WHERE {project} AND runs.agent_id = ?{agent} AND {HAS_RECORDED_SEND}
             ORDER BY runs.id DESC LIMIT ?{limit}"
        ),
        &params,
    )?
    .iter()
    .map(|row| debug_run(row, agent_name))
    .collect()
}

fn debug_run(row: &[Sql], agent_name: &str) -> Result<Value, String> {
    // Drizzle parses every json column of the row, the two nothing shows included.
    let verification = json_column(at(row, 16))?;
    let checks = json_column(at(row, 17))?;
    json_column(at(row, 18))?;
    json_column(at(row, 19))?;
    let turns_scope = match text(at(row, 12))? {
        None => Value::Null,
        Some(scope) if scope == "turn" || scope == "session" => Value::String(scope),
        Some(scope) => return Err(format!("turns scope {scope:?}")),
    };
    let provider = text(at(row, 21))?;
    let verification_ok = match &verification {
        Some(value) if truthy(value) => Value::Bool(match value {
            Value::Object(map) => map.get("ok").is_some_and(truthy),
            _ => false,
        }),
        _ => Value::Null,
    };
    let action = text_required(at(row, 2))?;
    Ok(json!({
        "id": text_required(at(row, 0))?,
        "agentId": optional_text(text(at(row, 1))?),
        "agentName": agent_name,
        "actionName": action,
        "action": action,
        "status": text_required(at(row, 3))?,
        "attempt": js_number(number_required(at(row, 4))?),
        "threadId": optional_text(text(at(row, 5))?),
        "error": optional_text(text(at(row, 6))?),
        "tokensIn": optional_number(number(at(row, 7))?),
        "tokensOut": optional_number(number(at(row, 8))?),
        "cacheReadTokens": optional_number(number(at(row, 9))?),
        "cacheWriteTokens": optional_number(number(at(row, 10))?),
        "turns": optional_number(number(at(row, 11))?),
        "turnsScope": turns_scope,
        "costCents": optional_number(number(at(row, 13))?),
        "startedAt": optional_number(number(at(row, 14))?),
        "endedAt": optional_number(number(at(row, 15))?),
        "verificationOk": verification_ok,
        "verificationNotChecked": not_checked_of(verification.as_ref()),
        "checks": run_checks(checks)?,
        "steerable": provider.as_deref().is_some_and(|provider| provider == "claude" || provider == "codex"),
        "itemId": text_required(at(row, 20))?,
        "itemKey": text_required(at(row, 23))?,
        "itemTitle": text_required(at(row, 24))?,
        "provider": optional_text(provider),
        "cwd": optional_text(text(at(row, 22))?),
    }))
}

/// `notCheckedOf`: the steps verification skipped for want of a command, by name.
fn not_checked_of(verification: Option<&Value>) -> Vec<String> {
    let Some(Value::Object(verification)) = verification else {
        return Vec::new();
    };
    let Some(Value::Array(steps)) = verification.get("steps") else {
        return Vec::new();
    };
    steps
        .iter()
        .filter_map(|step| {
            let Value::Object(step) = step else {
                return None;
            };
            let Some(Value::String(name)) = step.get("name") else {
                return None;
            };
            let legacy = step.get("ok") == Some(&Value::Bool(true))
                && ["test", "lint", "build"].contains(&name.as_str())
                && step.get("detail")
                    == Some(&Value::String(format!(
                        "No {name} command configured — skipped."
                    )));
            (step.get("skipped") == Some(&Value::Bool(true)) || legacy).then(|| name.clone())
        })
        .collect()
}

/// `run.checks ?? []` through `z.array(RunCheckSchema)`, which keeps three keys of each.
fn run_checks(checks: Option<Value>) -> Result<Value, String> {
    let checks = match checks {
        None | Some(Value::Null) => return Ok(json!([])),
        Some(Value::Array(checks)) => checks,
        Some(other) => return Err(format!("checks {other}")),
    };
    checks
        .iter()
        .map(|check| match check {
            Value::Object(check) => match (
                check.get("key"),
                check.get("passed"),
                check.get("describes"),
            ) {
                (
                    Some(Value::String(key)),
                    Some(Value::Bool(passed)),
                    Some(Value::String(describes)),
                ) => Ok(json!({ "key": key, "passed": passed, "describes": describes })),
                _ => Err(format!("a check {check:?}")),
            },
            other => Err(format!("a check {other}")),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Value::Array)
}

// ── W8 C2: `runs:summary` (`runAnalysis.ts`'s `summariseRuns`), answered by the core ──────────

/// `RUN_GROUPINGS`.
const RUN_GROUPINGS: [&str; 4] = ["item", "action", "backend", "day"];

/// `RunSummaryRequestSchema`: the filters, then `groupBy`.
pub(crate) struct SummaryRequest {
    filters: Filters,
    group_by: &'static str,
}

/// `RunSummaryRequestSchema`, zod's words in its order: the filters' issues, then `groupBy`'s.
pub(crate) fn check_summary(payload: Option<&Value>) -> Result<SummaryRequest, Vec<String>> {
    let map = object(payload)?;
    let filters = check_filters(payload);
    let group_by = map
        .get("groupBy")
        .and_then(Value::as_str)
        .and_then(|asked| {
            RUN_GROUPINGS
                .into_iter()
                .find(|grouping| *grouping == asked)
        });
    match (filters, group_by) {
        (Ok(filters), Some(group_by)) => Ok(SummaryRequest { filters, group_by }),
        (filters, group_by) => {
            let mut issues = filters.err().unwrap_or_default();
            if group_by.is_none() {
                issues.push(
                    "Invalid option: expected one of \"item\"|\"action\"|\"backend\"|\"day\""
                        .to_owned(),
                );
            }
            Err(issues)
        }
    }
}

/// `summariseRuns(db, request)`: the runs `runs:list` reads, grouped, each group's totals and the
/// whole's. A `day` is the machine's local day (`formatDateKey`), as the daily budget's is.
pub(crate) fn summarise_runs(
    connection: &rusqlite::Connection,
    request: &SummaryRequest,
) -> Result<Value, String> {
    let records = run_record_values(connection, &request.filters)?;
    let group_by = request.group_by;
    let key_of = |record: &Value| -> Option<String> {
        match group_by {
            "item" => record["itemKey"].as_str().map(str::to_owned),
            "action" => record["action"].as_str().map(str::to_owned),
            "backend" => record["backend"].as_str().map(str::to_owned),
            _ => record["startedAt"]
                .as_f64()
                .map(crate::core::jobs::item::local_date_key),
        }
    };
    // Grouped on the item's id rather than its key, in the order each group is first met.
    let mut grouped: Vec<(Option<String>, Option<Value>, Vec<&Value>)> = Vec::new();
    for record in &records {
        let identity = if group_by == "item" {
            record["itemId"].as_str().map(str::to_owned)
        } else {
            key_of(record)
        };
        match grouped.iter_mut().find(|(seen, _, _)| *seen == identity) {
            Some((_, _, members)) => members.push(record),
            None => {
                let item_id = (group_by == "item").then(|| record["itemId"].clone());
                grouped.push((identity, item_id, vec![record]));
            }
        }
    }
    let mut groups: Vec<(Option<String>, Value)> = grouped
        .into_iter()
        .map(|(_, item_id, members)| {
            let key = key_of(members[0]);
            let mut group = Map::new();
            group.insert("key".into(), key.clone().map_or(Value::Null, Value::String));
            group.insert("itemId".into(), item_id.unwrap_or(Value::Null));
            if let Value::Object(totals) = totals_of(&members) {
                group.extend(totals);
            }
            (key, Value::Object(group))
        })
        .collect();
    // Keys in order (EO-9 before EO-10, days by date), the runs with no key last.
    groups.sort_by(|(a, _), (b, _)| match (a, b) {
        (a, b) if a == b => Ordering::Equal,
        (None, _) => Ordering::Greater,
        (_, None) => Ordering::Less,
        (Some(a), Some(b)) => crate::core::providers::paths::locale_compare_numeric(a, b),
    });
    let all: Vec<&Value> = records.iter().collect();
    Ok(json!({
        "groupBy": group_by,
        "groups": groups.into_iter().map(|(_, group)| group).collect::<Vec<_>>(),
        "overall": totals_of(&all),
    }))
}

/// `minutes(ms)`: to two places.
fn minutes(ms: f64) -> Value {
    js_number(math_round(ms / 60_000.0 * 100.0) / 100.0)
}

/// `totalsOf(records)`: the figures for a set of runs, cost summed in micro-cents and rounded once.
fn totals_of(records: &[&Value]) -> Value {
    let mut active = 0.0;
    let mut first_start: Option<f64> = None;
    let mut last_end: Option<f64> = None;
    let (mut tokens_in, mut tokens_out, mut cache_read, mut cache_write) = (0.0, 0.0, 0.0, 0.0);
    let (mut microcents, mut reviews, mut rejections) = (0.0, 0.0, 0.0);
    for record in records {
        let number = |key: &str| record[key].as_f64();
        if let Some(duration) = number("durationMs") {
            active += duration;
        }
        if let Some(started) = number("startedAt")
            && first_start.is_none_or(|first| started < first)
        {
            first_start = Some(started);
        }
        if let Some(ended) = number("endedAt")
            && last_end.is_none_or(|last| ended > last)
        {
            last_end = Some(ended);
        }
        tokens_in += number("tokensIn").unwrap_or(0.0);
        tokens_out += number("tokensOut").unwrap_or(0.0);
        cache_read += number("cacheReadTokens").unwrap_or(0.0);
        cache_write += number("cacheWriteTokens").unwrap_or(0.0);
        microcents += number("costMicrocents").unwrap_or(0.0);
        if !record["verdict"].is_null() {
            reviews += 1.0;
        }
        if record["verdict"] == "reject" {
            rejections += 1.0;
        }
    }
    let elapsed = match (first_start, last_end) {
        (Some(first), Some(last)) => minutes((last - first).max(0.0)),
        _ => Value::Null,
    };
    #[allow(clippy::cast_precision_loss)]
    let count = records.len() as f64;
    json!({
        "count": js_number(count),
        "activeMinutes": minutes(active),
        "elapsedMinutes": elapsed,
        "tokensIn": js_number(tokens_in),
        "tokensOut": js_number(tokens_out),
        "cacheReadTokens": js_number(cache_read),
        "cacheWriteTokens": js_number(cache_write),
        "costCents": js_number(math_round(microcents / MICROCENTS_PER_CENT)),
        "reviews": js_number(reviews),
        "rejections": js_number(rejections),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_javascript_writes_them() {
        assert_eq!(js_number(3.0).to_string(), "3");
        assert_eq!(js_number(-0.0).to_string(), "0");
        assert_eq!(js_number(1.5).to_string(), "1.5");
        assert_eq!(
            js_number(12_345_678_901_234_567_890.0).to_string(),
            "12345678901234567000"
        );
        assert_eq!(js_number(f64::INFINITY), Value::Null);
    }

    #[test]
    fn math_round_takes_halves_up() {
        assert_eq!(math_round(2.5), 3.0);
        assert_eq!(math_round(-2.5), -2.0);
        assert_eq!(math_round(0.499_999), 0.0);
    }

    #[test]
    fn strings_compare_by_utf16_code_unit() {
        // U+FF61 sorts before U+1F389 in UTF-8, after it in UTF-16.
        assert_eq!(js_cmp("\u{ff61}", "\u{1f389}"), Ordering::Greater);
        assert_eq!(js_cmp("a", "b"), Ordering::Less);
    }
}
