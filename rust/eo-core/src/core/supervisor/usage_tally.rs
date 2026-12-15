//! `usageTally.ts`: what one run consumed, by the rule each backend reports under — a turn is
//! added, a session replaces — with a resumed session's carried-in total taken off (EO-490,
//! EO-504) and money to the micro-cent beside the whole cents (EO-510).
//!
//! Numbers are JavaScript numbers (`f64`), and `Math.max` keeps its NaN, so a reading the
//! TypeScript would have summed into NaN does here too.

use serde_json::{Map, Value};

/// `MICROCENTS_PER_CENT` (`@eo/core`, side-calls.ts).
pub const MICROCENTS_PER_CENT: f64 = 1_000_000.0;

/// `Math.max(a, b)`: NaN wins.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn max_optional(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (None, b) => b,
        (a, None) => a,
        (Some(a), Some(b)) => Some(js_max(a, b)),
    }
}

fn add_optional(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (None, b) => b,
        (a, None) => a,
        (Some(a), Some(b)) => Some(a + b),
    }
}

fn subtract_optional(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(js_max(0.0, a - b)),
        (a, _) => a,
    }
}

/// `ThreadUsage`: where a session's running total stood.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadUsage {
    pub tokens_in: f64,
    pub tokens_out: f64,
    pub cache_read_tokens: Option<f64>,
    pub cache_write_tokens: Option<f64>,
    pub cost_cents: f64,
}

const NOTHING_CARRIED: ThreadUsage = ThreadUsage {
    tokens_in: 0.0,
    tokens_out: 0.0,
    cache_read_tokens: None,
    cache_write_tokens: None,
    cost_cents: 0.0,
};

fn number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::Null) => 0.0,
        _ => f64::NAN,
    }
}

/// A field that may be absent: `undefined` and `null` are both `None` (`?? null`).
fn optional(value: Option<&Value>) -> Option<f64> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => n.as_f64(),
        Some(other) if crate::core::unported::is_undefined(other) => None,
        Some(_) => Some(f64::NAN),
    }
}

fn js(n: f64) -> Value {
    eo_js::number_value(n)
}

fn js_optional(n: Option<f64>) -> Value {
    n.map_or(Value::Null, js)
}

impl ThreadUsage {
    /// From a row's JSON (`{ tokensIn, tokensOut, cacheReadTokens, cacheWriteTokens, costCents }`).
    pub fn of(value: &Value) -> Self {
        Self {
            tokens_in: number(value.get("tokensIn")),
            tokens_out: number(value.get("tokensOut")),
            cache_read_tokens: optional(value.get("cacheReadTokens")),
            cache_write_tokens: optional(value.get("cacheWriteTokens")),
            cost_cents: number(value.get("costCents")),
        }
    }

    pub fn to_json(self) -> Value {
        let mut out = Map::new();
        out.insert("tokensIn".into(), js(self.tokens_in));
        out.insert("tokensOut".into(), js(self.tokens_out));
        out.insert(
            "cacheReadTokens".into(),
            js_optional(self.cache_read_tokens),
        );
        out.insert(
            "cacheWriteTokens".into(),
            js_optional(self.cache_write_tokens),
        );
        out.insert("costCents".into(), js(self.cost_cents));
        Value::Object(out)
    }

    fn plus(self, own: Self) -> Self {
        Self {
            tokens_in: self.tokens_in + own.tokens_in,
            tokens_out: self.tokens_out + own.tokens_out,
            cache_read_tokens: add_optional(self.cache_read_tokens, own.cache_read_tokens),
            cache_write_tokens: add_optional(self.cache_write_tokens, own.cache_write_tokens),
            cost_cents: self.cost_cents + own.cost_cents,
        }
    }
}

/// What the tally keeps (`Tallied`): the totals, and the cost unrounded beside them.
#[derive(Clone, Debug, PartialEq)]
struct Tallied {
    tokens_in: f64,
    tokens_out: f64,
    cache_read_tokens: Option<f64>,
    cache_write_tokens: Option<f64>,
    turns: Option<f64>,
    turns_scope: Option<String>,
    cost_cents: f64,
    cost_microcents: f64,
}

const ZERO: Tallied = Tallied {
    tokens_in: 0.0,
    tokens_out: 0.0,
    cache_read_tokens: None,
    cache_write_tokens: None,
    turns: None,
    turns_scope: None,
    cost_cents: 0.0,
    cost_microcents: 0.0,
};

impl Tallied {
    fn usage(&self) -> ThreadUsage {
        ThreadUsage {
            tokens_in: self.tokens_in,
            tokens_out: self.tokens_out,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            cost_cents: self.cost_cents,
        }
    }
}

/// Every figure both report is at least the carried one's.
fn includes(reading: &ThreadUsage, carried: &ThreadUsage) -> bool {
    let at_least = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => a >= b,
        _ => true,
    };
    reading.tokens_in >= carried.tokens_in
        && reading.tokens_out >= carried.tokens_out
        && reading.cost_cents >= carried.cost_cents
        && at_least(reading.cache_read_tokens, carried.cache_read_tokens)
        && at_least(reading.cache_write_tokens, carried.cache_write_tokens)
}

fn less(reading: &Tallied, carried: &ThreadUsage) -> Tallied {
    Tallied {
        tokens_in: js_max(0.0, reading.tokens_in - carried.tokens_in),
        tokens_out: js_max(0.0, reading.tokens_out - carried.tokens_out),
        cache_read_tokens: subtract_optional(reading.cache_read_tokens, carried.cache_read_tokens),
        cache_write_tokens: subtract_optional(
            reading.cache_write_tokens,
            carried.cache_write_tokens,
        ),
        cost_cents: js_max(0.0, reading.cost_cents - carried.cost_cents),
        cost_microcents: js_max(
            0.0,
            reading.cost_microcents - carried.cost_cents * MICROCENTS_PER_CENT,
        ),
        ..reading.clone()
    }
}

/// One earlier run on a thread (`ThreadRunUsage`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadRunUsage {
    pub recorded: Option<ThreadUsage>,
    pub session_ended_on: Option<ThreadUsage>,
}

impl ThreadRunUsage {
    pub fn of(value: &Value) -> Self {
        let usage = |key: &str| {
            value
                .get(key)
                .filter(|found| found.is_object())
                .map(ThreadUsage::of)
        };
        Self {
            recorded: usage("recorded"),
            session_ended_on: usage("sessionEndedOn"),
        }
    }
}

/// `sessionTotalBefore(history)`: where a thread's session stood when its earlier runs were done
/// with it (EO-504), the history oldest first. `None` for a thread with nothing recorded on it.
pub fn session_total_before(history: &[ThreadRunUsage]) -> Option<ThreadUsage> {
    let mut total: Option<ThreadUsage> = None;
    for run in history {
        if let Some(ended_on) = run.session_ended_on {
            total = Some(ended_on);
            continue;
        }
        let Some(recorded) = run.recorded else {
            continue;
        };
        total = Some(match total {
            Some(so_far) if !includes(&recorded, &so_far) => so_far.plus(recorded),
            _ => recorded,
        });
    }
    total
}

fn reading_of(event: &Value) -> Tallied {
    let scope = event
        .get("scope")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let cost_cents = optional(event.get("costCents"));
    Tallied {
        tokens_in: number(event.get("tokensIn")),
        tokens_out: number(event.get("tokensOut")),
        cache_read_tokens: optional(event.get("cacheReadTokens")),
        cache_write_tokens: optional(event.get("cacheWriteTokens")),
        // A turn-scoped reading with no count is the one turn it describes.
        turns: optional(event.get("turns"))
            .or_else(|| (scope.as_deref() == Some("turn")).then_some(1.0)),
        turns_scope: scope,
        cost_cents: cost_cents.unwrap_or(0.0),
        cost_microcents: optional(event.get("costMicrocents"))
            .unwrap_or(cost_cents.unwrap_or(0.0) * MICROCENTS_PER_CENT),
    }
}

fn add(a: &Tallied, b: &Tallied) -> Tallied {
    Tallied {
        tokens_in: a.tokens_in + b.tokens_in,
        tokens_out: a.tokens_out + b.tokens_out,
        cache_read_tokens: add_optional(a.cache_read_tokens, b.cache_read_tokens),
        cache_write_tokens: add_optional(a.cache_write_tokens, b.cache_write_tokens),
        turns: add_optional(a.turns, b.turns),
        turns_scope: b.turns_scope.clone().or_else(|| a.turns_scope.clone()),
        cost_cents: a.cost_cents + b.cost_cents,
        cost_microcents: a.cost_microcents + b.cost_microcents,
    }
}

/// `UsageTotals`: what one run's row records.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageTotals {
    pub tokens_in: f64,
    pub tokens_out: f64,
    pub cache_read_tokens: Option<f64>,
    pub cache_write_tokens: Option<f64>,
    pub cost_cents: f64,
    pub turns: Option<f64>,
    pub turns_scope: Option<String>,
}

impl UsageTotals {
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("tokensIn".into(), js(self.tokens_in));
        out.insert("tokensOut".into(), js(self.tokens_out));
        out.insert(
            "cacheReadTokens".into(),
            js_optional(self.cache_read_tokens),
        );
        out.insert(
            "cacheWriteTokens".into(),
            js_optional(self.cache_write_tokens),
        );
        out.insert("costCents".into(), js(self.cost_cents));
        out.insert("turns".into(), js_optional(self.turns));
        out.insert(
            "turnsScope".into(),
            self.turns_scope.clone().map_or(Value::Null, Value::String),
        );
        Value::Object(out)
    }
}

/// `createUsageTally(options)`: one run's tally, stream by stream.
pub struct UsageTally {
    banked: Tallied,
    /// What the current stream's running total may already include.
    carried: ThreadUsage,
    /// Whether the current stream's running total went on from `carried`; `None` until decided.
    goes_on: Option<bool>,
    /// The current stream's latest session reading, figure by figure forwards only.
    session: Tallied,
    /// Turn-scoped readings from the current stream, which accumulate.
    turn_scoped: Tallied,
    /// The highest turn count any session reading has claimed, across every stream of this run.
    session_turns_high_water: Option<f64>,
    /// The current stream's newest reading that said anything about tokens or money.
    last_reading: Option<Tallied>,
    /// The session's total as the last stream that read one left it.
    ended_on: Option<ThreadUsage>,
}

impl UsageTally {
    /// `earlierOnThread`: where the session this run resumes stood when it began, if it does.
    pub fn new(earlier_on_thread: Option<ThreadUsage>) -> Self {
        Self {
            banked: ZERO,
            carried: earlier_on_thread.unwrap_or(NOTHING_CARRIED),
            goes_on: None,
            session: ZERO,
            turn_scoped: ZERO,
            session_turns_high_water: None,
            last_reading: None,
            ended_on: None,
        }
    }

    fn own_session(&self) -> Tallied {
        if self.goes_on == Some(true) {
            less(&self.session, &self.carried)
        } else {
            self.session.clone()
        }
    }

    fn combined(&self) -> Tallied {
        Tallied {
            turns: None,
            ..add(&self.banked, &add(&self.own_session(), &self.turn_scoped))
        }
    }

    fn scope(&self) -> Option<String> {
        self.session
            .turns_scope
            .clone()
            .or_else(|| self.turn_scoped.turns_scope.clone())
            .or_else(|| self.banked.turns_scope.clone())
    }

    fn counted_turns(&self) -> Option<f64> {
        add_optional(
            add_optional(self.banked.turns, self.turn_scoped.turns),
            self.session_turns_high_water,
        )
    }

    fn session_now(&self) -> Option<ThreadUsage> {
        let Some(last) = &self.last_reading else {
            return self.ended_on;
        };
        let known = if self.goes_on == Some(true) {
            self.carried
        } else {
            NOTHING_CARRIED
        };
        Some(ThreadUsage {
            tokens_in: last.tokens_in,
            tokens_out: last.tokens_out,
            cache_read_tokens: last.cache_read_tokens.or(known.cache_read_tokens),
            cache_write_tokens: last.cache_write_tokens.or(known.cache_write_tokens),
            cost_cents: last.cost_cents,
        })
    }

    /// Takes one reading (a `UsageEvent` as JSON). False when there was nothing in it.
    pub fn record(&mut self, event: &Value) -> bool {
        let reading = reading_of(event);
        if event.get("scope").and_then(Value::as_str) == Some("turn") {
            self.turn_scoped = add(&self.turn_scoped, &reading);
            return true;
        }
        // A session reading supersedes the last one — but only a real one.
        if reading.tokens_in == 0.0
            && reading.tokens_out == 0.0
            && reading.cost_cents == 0.0
            && reading.cost_microcents == 0.0
            && reading.turns.is_none()
        {
            return false;
        }
        let says_something = reading.tokens_in > 0.0
            || reading.tokens_out > 0.0
            || reading.cost_cents > 0.0
            || reading.cost_microcents > 0.0;
        if self.goes_on.is_none() && says_something {
            self.goes_on = Some(includes(&reading.usage(), &self.carried));
        }
        if says_something {
            self.last_reading = Some(reading.clone());
        }
        // Field-wise forwards only.
        self.session = Tallied {
            tokens_in: js_max(self.session.tokens_in, reading.tokens_in),
            tokens_out: js_max(self.session.tokens_out, reading.tokens_out),
            cache_read_tokens: max_optional(
                self.session.cache_read_tokens,
                reading.cache_read_tokens,
            ),
            cache_write_tokens: max_optional(
                self.session.cache_write_tokens,
                reading.cache_write_tokens,
            ),
            turns: max_optional(self.session.turns, reading.turns),
            turns_scope: reading.turns_scope.clone(),
            cost_cents: js_max(self.session.cost_cents, reading.cost_cents),
            cost_microcents: js_max(self.session.cost_microcents, reading.cost_microcents),
        };
        if let Some(turns) = reading.turns {
            self.session_turns_high_water =
                Some(js_max(self.session_turns_high_water.unwrap_or(0.0), turns));
        }
        true
    }

    /// The run's totals as they stand, in whole cents.
    pub fn totals(&self) -> UsageTotals {
        let combined = self.combined();
        UsageTotals {
            tokens_in: combined.tokens_in,
            tokens_out: combined.tokens_out,
            cache_read_tokens: combined.cache_read_tokens,
            cache_write_tokens: combined.cache_write_tokens,
            cost_cents: combined.cost_cents,
            turns: self.counted_turns(),
            turns_scope: self.scope(),
        }
    }

    /// `totals().costCents` before it was rounded, in micro-cents.
    pub fn cost_microcents(&self) -> f64 {
        self.combined().cost_microcents
    }

    /// Ends the current provider stream and banks what it reported.
    pub fn commit(&mut self) {
        // The session's turn claim is deliberately not banked.
        self.banked = Tallied {
            turns: add_optional(self.banked.turns, self.turn_scoped.turns),
            turns_scope: self.scope(),
            ..self.combined()
        };
        let left_at = self.session_now();
        if let (Some(_), Some(left_at)) = (&self.last_reading, left_at) {
            self.carried = left_at;
            self.ended_on = Some(left_at);
        }
        self.last_reading = None;
        self.session = ZERO;
        self.turn_scoped = ZERO;
        self.goes_on = None;
    }

    /// The session's running total as the run last read it (EO-504).
    pub fn session_total(&self) -> Option<ThreadUsage> {
        self.session_now()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_resumed_session_records_only_its_own_spend() {
        let carried = ThreadUsage {
            tokens_in: 100.0,
            tokens_out: 10.0,
            cache_read_tokens: None,
            cache_write_tokens: None,
            cost_cents: 5.0,
        };
        let mut tally = UsageTally::new(Some(carried));
        assert!(tally.record(&json!({ "type": "usage", "scope": "session", "tokensIn": 150, "tokensOut": 30, "costCents": 8, "turns": 2 })));
        let totals = tally.totals();
        assert_eq!(
            (totals.tokens_in, totals.tokens_out, totals.cost_cents),
            (50.0, 20.0, 3.0)
        );
        assert_eq!(totals.turns, Some(2.0));
        assert!(!tally.record(
            &json!({ "type": "usage", "scope": "session", "tokensIn": 0, "tokensOut": 0 })
        ));
    }
}
