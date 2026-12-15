//! The writes of one route group made in Rust (`src/ported/PORTING.md`, "Writes"): the
//! channels whose handlers only write the database and emit pushes. The candidates are every
//! write channel of memory:*, guards:*, settings:*, assist:*, suggestions:*, gallery:*.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]. A candidate that
//! reaches the engine, the supervisor, the outbox, the file system, the keychain or the network
//! stays with the backend; the reasons are recorded here.
//!
//! Ported:
//!
//! - `guards:set` — `writeGuards` (`ipc/configCommands.ts`): every pipeline step's time limit
//!   held to the run timeout (`timeLimitBoundProblem`, `@eo/core`'s `limits.ts`) and the skill
//!   archive count to the stale count; refused naming each, with what is stored now
//!   (`readGuards`), or else the parsed guardrails stored whole as `engine.guards`. No push.
//!   Nothing the backend holds in memory is passed by: the supervisor asks `readGuards(db)` for
//!   its caps and budgets on every tick (`engine.ts`, `limits` and `guards`), and every other
//!   reader asks it at each use, so the next tick reads what was written here. The channel is
//!   in no published section (`SECTION_LOCKED_CHANNELS`, `sections.test.ts`: "locks nothing
//!   under policy"), so no lock is asked before it.
//!
//! Left with the backend:
//!
//! - `settings:set` — `writeSettings` answers `readSettings`, whose `branchPrefix` derives a
//!   prefix from git config and saves it when none is stored (`branchPrefix`, EO-15): another
//!   process. And `jiraPullMinutes` is the Jira poller's interval.
//! - `memory:add`, `memory:edit`, `memory:retire`, `memory:restore` — `record.writeMemory`
//!   (`record/deviceRecord.ts`): for a project somebody moved to the organisation, the write is
//!   made on the organisation's server (`remoteRecord.ts`), over the network, and refused when it
//!   cannot be reached. Which record holds the scope is decided per call, and a ported handler
//!   cannot hand one call back to the backend.
//! - `memory:restoreConsolidation` — `record.restoreMemoryConsolidation`: the same choice of
//!   record, and for a consolidation this database does not hold, whether the remote record is
//!   linked (`remote.linked()`), which is the backend's memory.
//! - `memory:consolidateNow` — handed to the supervisor, which owns the consolidator's queue.
//! - `guards:runMemory` — not a write: what this machine's memory and systemd allow.
//! - `assist:open`, `assist:new`, `assist:resume`, `assist:settings`, `assist:withdraw`,
//!   `assist:fork` — each answers the chat as `conversationView` draws it, whose state and
//!   buttons turn on `approvableIds`: whether each proposal's run result parses against
//!   `AssistOutputSchema` and the work-proposal schemas, which have no Rust port (the reason
//!   `assist:list` is left in `knowledge.rs`). And the writes beneath them post comments
//!   (`postComment`), which notify the backend's in-memory listeners (`notifyCommentPosted`) and
//!   may queue tracker work in the outbox. `assist:settings` also asks the backend's capability
//!   table of the assistant's runtime, and `assist:open` and `assist:new` start chats through
//!   `openAssistRoom`, which archives idle chats by an expiry read at each call.
//! - `assist:reorder` — answers `listAssist`, which turns on `approvableIds` as above.
//! - `assist:clear`, `assist:remove`, `assist:removeMany`, `assist:send`, `assist:stop`,
//!   `assist:prewarm`, `assist:answer`, `assist:approve`, `assist:applyChange`,
//!   `assist:applyCard`, `assist:publishNew`, `assist:publishOnRecord`,
//!   `assist:approveAndPublish`, `assist:publishTrial`, `assist:approveDesign`,
//!   `assist:openUpdateConflict` — each is handed the engine: to cancel or start a turn, to warm
//!   a backend, to save a pipeline through it, or to run module tests in its queue; several also
//!   remove attachment files, ask the organisation's record, or dispatch another channel.
//! - `assist:suggestionUsed` — recorded only for a suggestion the engine remembers making
//!   (`engine.suggestedReplyMade`), which is in its memory.
//! - `assist:draftPublished` — reads the draft card's run result through
//!   `assistDraftForPublish` (`AssistOutputSchema`, no Rust port), and whether the update is held
//!   elsewhere turns on the record's role, which the device record registers in memory
//!   (`isReplica`).
//! - `assist:card`, `assist:proposal`, `assist:earlier`, `assist:draft` — reads, not writes
//!   (`assist:card` also reads attachment files, `assist:draft` asks the record).
//! - `suggestions:create` — the export document is held to the whole pipeline document schema
//!   (`parseExport`), and the suggestion is filed with `createItem` and `postOutputComment`,
//!   which notifies the backend's comment listeners and may queue outbox work. The core answers
//!   it where it owns `core` since W8 LD-2 (`core/channels/pipelines/suggesting.rs`).
//! - `gallery:preview`, `gallery:use`, `gallery:needs`, `gallery:staffRole`,
//!   `gallery:staffAssistant`, `gallery:openFirstItemChat` — each is given the gallery context
//!   first, which asks every installed backend's CLI whether it is signed in
//!   (`signedInBackends`); the templates come from the bundled directory, the index over the
//!   network, and the tokens the gallery last listed, held in memory. `gallery:openFirstItemChat`
//!   is handed the engine too.
//! - `gallery:attachWorkspace` — checks the path on disk, and with git for a repository.

use std::sync::Arc;

use rusqlite::Transaction;
use rusqlite::types::ValueRef;
use serde_json::{Map, Value, json};

use super::js;
use super::store::{Store, setting_in};
use super::write::Writer;
use super::{expected, object};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 1] = ["guards:set"];

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    // Every read `writeGuards` makes is made inside the write's own transaction.
    let _ = store;
    router.with("guards:set", move |request: Request| -> Answer {
        answer(&request, check_guards, |guards| {
            write_guards(&writer, guards)
        })
    })
}

/// A write's outcome: `Some` the response, `None` a response that fails its own schema.
type Written = Result<Option<Value>, String>;

/// `handleIpcRequest` (`ipc/handleRequest.ts`): the payload checked, the handler run, its answer
/// held to the response schema. A handler whose answer fails the schema is answered as the
/// backend the recordings come from answers it (`String(error)`, `knowledge.rs` says why).
fn answer<P>(
    request: &Request,
    check: impl FnOnce(Option<&Value>) -> Result<P, Vec<String>>,
    write: impl FnOnce(P) -> Written,
) -> Answer {
    let channel = &request.channel;
    super::ready(match check(request.payload.as_ref()) {
        Err(issues) => super::refused(channel, issues),
        Ok(payload) => match write(payload) {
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
                eprintln!("[eo-shell] {channel} could not be written: {error}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        },
    })
}

// ── GuardConfigSchema, in zod's words ──────────────────────────────

const GUARDS_KEY: &str = "engine.guards";
/// `RETIRED_GUARD_KEYS`: ignored when read.
const RETIRED_GUARD_KEYS: [&str; 2] = ["memoryScopeMaxEntries", "memoryScopeMaxChars"];
/// `Number.MAX_SAFE_INTEGER`, the bound of `z.number().int()`.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// What `GuardConfigSchema` asks of one field (public for the settings a pack checks, W8 C3).
pub enum Rule {
    /// `z.number().int()`, at least `min` (`.positive()` is above 0, which zod words apart from
    /// `.min(…)` and `.nonnegative()`), at most `max`, and `.nullable()` where `nullable`.
    Int {
        min: f64,
        above: bool,
        max: Option<f64>,
        nullable: bool,
    },
    Bool,
}

/// `.positive().max(max)`.
const fn positive(max: f64) -> Rule {
    Rule::Int {
        min: 0.0,
        above: true,
        max: Some(max),
        nullable: false,
    }
}

/// `.nonnegative()`, nullable or not.
const fn nonnegative(nullable: bool) -> Rule {
    Rule::Int {
        min: 0.0,
        above: false,
        max: None,
        nullable,
    }
}

/// `GuardConfigSchema`'s fields in its order, each with `DEFAULT_GUARD_CONFIG`'s value.
pub(crate) fn guard_fields() -> [(&'static str, Rule, Value); 20] {
    let unbounded_positive = Rule::Int {
        min: 0.0,
        above: true,
        max: None,
        nullable: false,
    };
    [
        ("globalConcurrency", positive(16.0), json!(1)),
        ("perRepositoryConcurrency", positive(16.0), json!(1)),
        ("perAgentConcurrency", positive(16.0), json!(1)),
        ("perItemAttemptLimit", positive(20.0), json!(3)),
        ("wallClockTimeoutMs", unbounded_positive, json!(7_200_000)),
        ("inactivityTimeoutMs", nonnegative(false), json!(600_000)),
        ("perItemBudgetCents", nonnegative(true), Value::Null),
        ("dailyBudgetCents", nonnegative(true), json!(5_000)),
        ("interpretReplies", Rule::Bool, json!(true)),
        ("agentMentionDepth", positive(20.0), json!(3)),
        ("watchRoundTripsPerItem", positive(100.0), json!(5)),
        ("memoryDeliveryChars", positive(40_000.0), json!(4_000)),
        ("skillStaleAfterRuns", positive(10_000.0), json!(20)),
        ("skillArchiveAfterRuns", positive(10_000.0), json!(50)),
        ("skillMaxBodyChars", positive(1_000_000.0), json!(8_000)),
        ("trialsFirst", Rule::Bool, json!(true)),
        ("trialRoundsPerDraft", positive(100.0), json!(8)),
        ("trialBudgetCentsPerDraft", nonnegative(true), Value::Null),
        ("trialStopOnRepeatedFailure", Rule::Bool, json!(true)),
        (
            "runMemoryMaxMb",
            Rule::Int {
                min: 256.0,
                above: false,
                max: Some(1_048_576.0),
                nullable: true,
            },
            Value::Null,
        ),
    ]
}

/// A bound as zod writes it: a whole number, without a fraction.
fn bound(x: f64) -> String {
    js::number(x).to_string()
}

/// One field held to its rule: the value as zod passes it on, or `None` with its issues added.
///
/// `z.number().int()` in zod 4 is a safe-integer format: a fraction is the one issue and stops
/// the field's checks there; a whole number outside the safe range is an issue and the checks
/// after it still run. Every check after it is reported, in the order the schema states them.
pub fn held(rule: &Rule, value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    match rule {
        Rule::Bool => match value {
            Some(Value::Bool(flag)) => Some(Value::Bool(*flag)),
            other => {
                issues.push(expected("boolean", other));
                None
            }
        },
        Rule::Int { nullable: true, .. } if matches!(value, Some(Value::Null)) => Some(Value::Null),
        Rule::Int {
            min,
            above,
            max,
            nullable: _,
        } => {
            let Some(Value::Number(number)) = value else {
                issues.push(expected("number", value));
                return None;
            };
            let x = number.as_f64().unwrap_or(f64::NAN);
            if x.fract() != 0.0 || !x.is_finite() {
                issues.push("Invalid input: expected int, received number".to_owned());
                return None;
            }
            let before = issues.len();
            if x > MAX_SAFE {
                issues.push(format!("Too big: expected int to be <={}", bound(MAX_SAFE)));
            } else if x < -MAX_SAFE {
                issues.push(format!(
                    "Too small: expected int to be >={}",
                    bound(-MAX_SAFE)
                ));
            }
            if *above && x <= *min {
                issues.push(format!("Too small: expected number to be >{}", bound(*min)));
            } else if !*above && x < *min {
                issues.push(format!(
                    "Too small: expected number to be >={}",
                    bound(*min)
                ));
            }
            if let Some(max) = max
                && x > *max
            {
                issues.push(format!("Too big: expected number to be <={}", bound(*max)));
            }
            (issues.len() == before).then(|| js::number(x))
        }
    }
}

/// The guardrails a write sends, parsed: every field in the schema's order (which is the order
/// zod builds its output in, and so the order `setSetting` stores), unknown keys dropped.
fn check_guards(payload: Option<&Value>) -> Result<Map<String, Value>, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let mut guards = Map::new();
    for (name, rule, _) in guard_fields() {
        if let Some(value) = held(&rule, fields.get(name), &mut issues) {
            guards.insert(name.to_owned(), value);
        }
    }
    if issues.is_empty() {
        Ok(guards)
    } else {
        Err(issues)
    }
}

/// `readGuards`, held to `GuardConfigSchema` as the response holds it: the saved object spread
/// over `DEFAULT_GUARD_CONFIG`, less the retired keys. Spreading anything but an object adds no
/// key the schema keeps. `None` where a value fails the schema.
fn read_guards(transaction: &Transaction<'_>) -> rusqlite::Result<Option<Value>> {
    let saved = match setting_in(transaction, GUARDS_KEY)? {
        Some(Value::Object(saved)) => saved,
        _ => Map::new(),
    };
    let mut guards = Map::new();
    for (name, rule, default) in guard_fields() {
        let value = match saved.get(name) {
            Some(value) if !RETIRED_GUARD_KEYS.contains(&name) => value,
            _ => &default,
        };
        let Some(value) = held(&rule, Some(value), &mut Vec::new()) else {
            return Ok(None);
        };
        guards.insert(name.to_owned(), value);
    }
    Ok(Some(Value::Object(guards)))
}

// ── guards:set ─────────────────────────────────────────────────────

/// `writeGuards`: the problems, steps first, then the skill counts; refused with what is stored
/// now, or stored whole.
fn write_guards(writer: &Writer, guards: Map<String, Value>) -> Written {
    let whole = |name: &str| guards.get(name).and_then(Value::as_f64).unwrap_or(f64::NAN);
    let run_timeout = whole("wallClockTimeoutMs");
    let archive_after = whole("skillArchiveAfterRuns");
    let stale_after = whole("skillStaleAfterRuns");
    writer.write(|transaction| {
        let mut problems = step_problems(transaction, run_timeout)?;
        // A skill is stale before it is archived (EO-720).
        if archive_after < stale_after {
            problems.push(format!(
                "A skill is archived after {} runs without a load, which is before it would go stale at {}. Make the archive count at least the stale count.",
                js_string(archive_after),
                js_string(stale_after)
            ));
        }
        if !problems.is_empty() {
            return Ok(read_guards(transaction)?.map(
                |stored| json!({ "saved": false, "guards": stored, "problems": problems }),
            ));
        }
        let stored = Value::Object(guards.clone());
        writer.set_setting(transaction, GUARDS_KEY, &stored)?;
        Ok(Some(
            json!({ "saved": true, "guards": stored, "problems": [] }),
        ))
    })
}

/// `listPipelineSteps(db)` (by pipeline, then position), each step with a time limit held to
/// the run timeout (`timeLimitBoundProblem`). Drizzle parses a step's JSON columns as it maps
/// the row, so a step whose `inputs`, `results` or `brief` is not JSON fails the write as it
/// fails the TypeScript's.
fn step_problems(transaction: &Transaction<'_>, run_timeout: f64) -> rusqlite::Result<Vec<String>> {
    let mut statement = transaction.prepare(
        "SELECT name, timeout_ms, inputs, results, brief FROM pipeline_steps \
         ORDER BY pipeline_id ASC, position ASC",
    )?;
    let mut rows = statement.query([])?;
    let mut problems = Vec::new();
    while let Some(row) = rows.next()? {
        for column in 2..=4 {
            json_column(row.get_ref(column)?, column)?;
        }
        let name: String = row.get(0)?;
        let timeout = row.get_ref(1)?;
        let (limit, written) = match timeout {
            ValueRef::Null => continue,
            ValueRef::Text(text) => {
                let text = String::from_utf8_lossy(text).into_owned();
                (js::string_to_number(&text), text)
            }
            other => {
                let limit = js::sql_to_number(other);
                (limit, js_string(limit))
            }
        };
        // `timeoutMs <= runTimeoutMs`, which a `NaN` fails.
        if limit <= run_timeout {
            continue;
        }
        problems.push(format!(
            "\"{name}\" may run for {}, which is longer than the run timeout of {}. Raise the run timeout under Settings → Guardrails, or lower this step's limit.",
            describe_duration(limit, &written),
            describe_duration(run_timeout, &js_string(run_timeout))
        ));
    }
    Ok(problems)
}

/// Drizzle's `text({ mode: "json" })`: `JSON.parse` of what the column holds, which throws for
/// anything that is not JSON. NULL is not parsed.
fn json_column(value: ValueRef<'_>, column: usize) -> rusqlite::Result<()> {
    let parsed = match value {
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) => return Ok(()),
        ValueRef::Text(text) | ValueRef::Blob(text) => {
            serde_json::from_slice::<serde::de::IgnoredAny>(text).map(|_| ())
        }
    };
    parsed.map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

/// `describeDuration(ms)`: minutes, then seconds, then milliseconds as written (`${ms}ms`).
/// `limit` is `Number(ms)`, which `%` and `/` work on; `written` is `${ms}`.
fn describe_duration(limit: f64, written: &str) -> String {
    let plural = |count: f64| if count == 1.0 { "" } else { "s" };
    if limit % 60_000.0 == 0.0 {
        let minutes = limit / 60_000.0;
        return format!("{} minute{}", js_string(minutes), plural(minutes));
    }
    if limit % 1000.0 == 0.0 {
        let seconds = limit / 1000.0;
        return format!("{} second{}", js_string(seconds), plural(seconds));
    }
    format!("{written}ms")
}

/// `String(x)` for a number: a whole number in the safe range without a fraction, `NaN` and the
/// infinities by name, and anything else as its shortest round-trip decimal.
fn js_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    js::number(x).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_as_a_person_typed_them() {
        assert_eq!(describe_duration(60_000.0, "60000"), "1 minute");
        assert_eq!(describe_duration(900_000.0, "900000"), "15 minutes");
        assert_eq!(describe_duration(1000.0, "1000"), "1 second");
        assert_eq!(describe_duration(90_000.0, "90000"), "90 seconds");
        assert_eq!(describe_duration(90_500.0, "90500"), "90500ms");
        assert_eq!(describe_duration(f64::NAN, "abc"), "abcms");
    }

    #[test]
    fn a_fraction_stops_a_field_and_a_huge_number_does_not() {
        let mut issues = Vec::new();
        assert_eq!(held(&positive(16.0), Some(&json!(0.5)), &mut issues), None);
        assert_eq!(issues, ["Invalid input: expected int, received number"]);
        issues.clear();
        assert_eq!(
            held(&positive(16.0), Some(&json!(1e300)), &mut issues),
            None
        );
        assert_eq!(
            issues,
            [
                "Too big: expected int to be <=9007199254740991",
                "Too big: expected number to be <=16"
            ]
        );
    }
}
