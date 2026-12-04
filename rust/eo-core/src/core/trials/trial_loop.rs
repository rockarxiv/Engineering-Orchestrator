//! A draft's test-fix loop (EO-586), as `trials/loop.ts` runs it: what a trial item does — reaches
//! an end, parks for a person, fails past its attempts, arrives on a person's step — wakes the
//! assistant in the conversation the trial came from with a comment saying what happened and what
//! EO makes of it; and the guardrails (rounds, spend, a repeated failure) stop the loop with an
//! escalation asking the person whether to keep going, publish anyway or discard (invariant 8).
//!
//! The TypeScript installs two listeners on the write buses (`installTrialLoop`); here they are
//! [`on_transition_applied`] and [`on_comment_posted`], for the core's bus to call at the flip.

use serde_json::{Map, Value, json};

use crate::core::memory::js::{get, items, number, strict_eq, string, text, to_string, truthy};
use crate::core::store::{Outcome, comments, guards, runs};
use crate::core::unported::Deps;

// recorded-literal: TERMINAL_TARGET from @eo/core
const TERMINAL_TARGET: &str = "terminal";
// recorded-literal: TRIAL_STOP_CHOICES from @eo/core
const TRIAL_STOP_CHOICES: [&str; 3] = ["Keep going", "Publish anyway", "Discard"];
/// `ASSIST_STEP` (`roles/conversationSteps.ts`): the step an open assistant conversation is on.
const ASSIST_STEP: &str = "assist";

fn field(value: &Value, key: &str) -> Value {
    get(value, key).cloned().unwrap_or(Value::Null)
}

fn notify(deps: Deps<'_>) -> Outcome<()> {
    deps.ask("engine.notifyStateChange", Vec::new()).map(|_| ())
}

/// The trial item, and its trial, a write is about — or `None` when it is about anything else.
fn trial_item_of(deps: Deps<'_>, item_id: &str) -> Outcome<Option<(Value, Value)>> {
    let Some(item) = deps.get_item(item_id)? else {
        return Ok(None);
    };
    if matches!(get(&item, "trialAt"), Some(Value::Null))
        || matches!(get(&item, "pipelineId"), Some(Value::Null))
    {
        return Ok(None);
    }
    let trial = deps.find("getTrialPipeline", vec![field(&item, "pipelineId")])?;
    Ok(trial.map(|trial| (item, trial)))
}

/// A step as the item's own version has it, else as it stands.
fn step_of(deps: Deps<'_>, item: &Value, step_id: &Value) -> Outcome<Option<Value>> {
    let bound = deps.find("boundGraphForItem", vec![item.clone()])?;
    if let Some(step) = bound.as_ref().and_then(|graph| {
        items(get(graph, "steps"))
            .iter()
            .find(|step| strict_eq(get(step, "id"), Some(step_id)))
    }) {
        return Ok(Some(step.clone()));
    }
    deps.find("getStep", vec![step_id.clone()])
}

/// What a trial item did, as `wake` is told it.
struct Woken {
    item: Value,
    trial: Value,
    event: &'static str,
    step: Value,
    result: String,
    detail: Option<String>,
    run_id: Value,
}

/// `wakeOnMove`, the transition listener: an arrival on an end or on a person's step.
pub fn on_transition_applied(deps: Deps<'_>, transition: &Value) -> Outcome<()> {
    let Some((item, trial)) = trial_item_of(deps, &string(transition, "itemId"))? else {
        return Ok(());
    };
    let Some(step) = step_of(deps, &item, &field(transition, "toStepId"))? else {
        return Ok(());
    };
    let event = if truthy(&step, "isTerminal") {
        "terminal"
    } else if text(&step, "type") == Some("user") {
        "person_step"
    } else {
        return Ok(());
    };
    let result = result_of_move(deps, &item, transition, &step)?;
    wake(
        deps,
        Woken {
            item,
            trial,
            event,
            step,
            result,
            detail: None,
            run_id: Value::Null,
        },
    )
}

/// `wakeOnFiling(db, deps, itemId)`: a test item filed on a person's step as the trial's first.
pub fn wake_on_filing(deps: Deps<'_>, item_id: &str) -> Outcome<()> {
    let Some((item, trial)) = trial_item_of(deps, item_id)? else {
        return Ok(());
    };
    if matches!(get(&item, "stepId"), Some(Value::Null)) {
        return Ok(());
    }
    let Some(step) = step_of(deps, &item, &field(&item, "stepId"))? else {
        return Ok(());
    };
    if text(&step, "type") != Some("user") {
        return Ok(());
    }
    wake(
        deps,
        Woken {
            item,
            trial,
            event: "person_step",
            step,
            result: "filed on it as the trial's first step".into(),
            detail: None,
            run_id: Value::Null,
        },
    )
}

/// `onComment`, the comment listener: a copy of a comment written elsewhere, or a person's, wakes
/// nothing; anything else may be a park.
pub fn on_comment_posted(deps: Deps<'_>, comment: &Value, context: &Value) -> Outcome<()> {
    if truthy(context, "staysHere") || text(comment, "authorType") == Some("human") {
        return Ok(());
    }
    wake_on_park(
        deps,
        comment,
        get(context, "endsRun") == Some(&Value::Bool(true)),
    )
}

fn wake_on_park(deps: Deps<'_>, comment: &Value, ends_run: bool) -> Outcome<()> {
    let kind = text(comment, "kind");
    if kind != Some("escalation") && kind != Some("question") && !ends_run {
        return Ok(());
    }
    let Some((item, trial)) = trial_item_of(deps, &string(comment, "itemId"))? else {
        return Ok(());
    };
    let mentions = comments::list_mentions_for_comment(deps.store, &string(comment, "id"))?;
    if !items(Some(&mentions))
        .iter()
        .any(|mention| text(mention, "targetType") == Some("human"))
    {
        return Ok(());
    }
    // One park is one wake: a run that asks three questions has parked once.
    if !matches!(get(comment, "runId"), Some(Value::Null)) {
        let woken = deps.ask(
            "trialOutcomeForRun",
            vec![
                field(&item, "id"),
                get(comment, "runId")
                    .cloned()
                    .unwrap_or_else(eo_js::undefined_value),
            ],
        )?;
        if eo_js::Js::of(&woken).truthy() {
            return Ok(());
        }
    }
    let step = if matches!(get(&item, "stepId"), Some(Value::Null)) {
        None
    } else {
        step_of(deps, &item, &field(&item, "stepId"))?
    };
    let Some(step) = step else {
        return Ok(());
    };
    let body = string(comment, "body");
    let attempts = kind == Some("escalation")
        && text(comment, "authorType") == Some("engine")
        && desktop_supervisor_rs::port::is_attempt_limit_stop(body.clone())
            .map_err(crate::core::memory::js::thrown)?;
    let result = if attempts {
        "failed past its attempts"
    } else if kind == Some("question") {
        "parked: asked a question"
    } else if kind == Some("output") {
        "parked: its output waits for you"
    } else {
        "parked: asked for attention"
    };
    wake(
        deps,
        Woken {
            item,
            trial,
            event: if attempts { "attempts" } else { "parked" },
            step,
            result: result.into(),
            detail: Some(body),
            run_id: field(comment, "runId"),
        },
    )
}

/// `/^decided "(.*?)"/.exec(reason)?.[1]`: the result a person pressed, as the reason says it.
fn pressed(reason: &str) -> Option<&str> {
    let rest = reason.strip_prefix("decided \"")?;
    let end = rest.find('"')?;
    let said = &rest[..end];
    // `.` matches no line terminator.
    (!said.contains(['\n', '\r', '\u{2028}', '\u{2029}'])).then_some(said)
}

fn result_of_move(deps: Deps<'_>, item: &Value, transition: &Value, to: &Value) -> Outcome<String> {
    if let Some(key) = get(transition, "resultKey").filter(|key| !key.is_null()) {
        return Ok(to_string(key));
    }
    let reason = get(transition, "reason").filter(|reason| !reason.is_null());
    if matches!(get(transition, "fromStepId"), Some(Value::Null)) {
        return Ok(reason.map_or_else(|| "moved".into(), to_string));
    }
    let bound = deps.find("boundGraphForItem", vec![item.clone()])?;
    let all = match bound
        .as_ref()
        .and_then(|graph| get(graph, "routes"))
        .filter(|routes| !routes.is_null())
    {
        Some(routes) => routes.clone(),
        None => deps.ask("listRoutesForPipeline", vec![field(to, "pipelineId")])?,
    };
    let routes: Vec<&Value> = items(Some(&all))
        .iter()
        .filter(|route| {
            strict_eq(get(route, "fromStepId"), get(transition, "fromStepId"))
                && (strict_eq(get(route, "target"), get(to, "id"))
                    || (text(route, "target") == Some(TERMINAL_TARGET) && truthy(to, "isTerminal")))
        })
        .collect();
    if routes.len() == 1 {
        return Ok(string(routes[0], "resultKey"));
    }
    let reported = match get(transition, "runId") {
        Some(Value::Null) => Value::Null,
        run_id => {
            let run = match run_id {
                Some(Value::String(id)) => runs::get_run(deps.store, id)?,
                _ => None,
            };
            explicit_result(run.as_ref().and_then(|run| get(run, "result")))
        }
    };
    if let Some(by_run) = routes
        .iter()
        .find(|route| strict_eq(get(route, "resultKey"), Some(&reported)))
    {
        return Ok(string(by_run, "resultKey"));
    }
    let pressed =
        pressed(reason.and_then(Value::as_str).unwrap_or_default()).map(|said| json!(said));
    if let Some(by_press) = routes
        .iter()
        .find(|route| strict_eq(get(route, "label"), pressed.as_ref()))
    {
        return Ok(string(by_press, "resultKey"));
    }
    if routes.len() > 1 {
        return Ok(format!(
            "one of {}",
            routes
                .iter()
                .map(|route| string(route, "resultKey"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(match get(transition, "reason") {
        Some(Value::Null) => "moved without a declared result".into(),
        Some(reason) => to_string(reason),
        None => "undefined".into(),
    })
}

/// The `result` a run's stored answer (`{ raw, parsed }`) names, or `null`.
fn explicit_result(result: Option<&Value>) -> Value {
    let Some(parsed) = result.and_then(|result| get(result, "parsed")) else {
        return Value::Null;
    };
    if !(parsed.is_object() || parsed.is_array()) {
        return Value::Null;
    }
    match get(parsed, "result") {
        Some(Value::String(named)) => json!(named),
        _ => Value::Null,
    }
}

fn failed_against(event: &str, step: &Value, expected: Option<&Value>) -> bool {
    match expected {
        Some(expected) => {
            !strict_eq(get(step, "id"), get(expected, "stepId")) && event != "person_step"
        }
        None => event == "parked" || event == "attempts",
    }
}

fn headline(event: &str) -> &'static str {
    match event {
        "terminal" => "A test item reached the end of the trial",
        "parked" => "A test item is waiting for attention",
        "attempts" => "A test item failed past its attempts",
        _ => "A test item is on a person's step",
    }
}

fn next(event: &str) -> &'static str {
    match event {
        "terminal" => {
            "Read its thread. If it did not end where it was expected to, change the draft and start another round; when every test item has, the draft is ready for the publish card: return `{ \"kind\": \"trialPublish\" }`."
        }
        "parked" => {
            "Read what it asked. Answer it on the person's behalf only from what they told you, the test items and the repository; anything else — a credential, more tools, a wider grant — goes to the person."
        }
        "attempts" => "Read why its runs failed, change the draft, and start another round.",
        _ => {
            "Press one of the step's results on the person's behalf, so that across the trials every result it declares is pressed at least once."
        }
    }
}

fn verdict(event: &str, failed: bool, at_expected: Option<bool>) -> &'static str {
    if event == "person_step" {
        return if at_expected == Some(true) {
            "this is the step it was expected to end on."
        } else {
            "not an end yet — it waits here for a press, and has not reached its expected outcome."
        };
    }
    match at_expected {
        None if failed => "it has stopped short of an end, which fails it.",
        None => "no expected outcome was set, so EO has nothing to judge it against.",
        Some(_) if failed => {
            "it is not where it was expected to end, so this test item has failed."
        }
        Some(_) => "it is where it was expected to end.",
    }
}

/// The first `units` UTF-16 code units of a string, cut back to a whole character.
fn utf16_prefix(text: &str, units: usize) -> &str {
    let mut used = 0;
    for (at, c) in text.char_indices() {
        if used + c.len_utf16() > units {
            return &text[..at];
        }
        used += c.len_utf16();
    }
    text
}

fn quoted(text: &str) -> String {
    let cut = if crate::core::memory::js::length(text) > 800 {
        format!("{}…", utf16_prefix(text, 800))
    } else {
        text.to_owned()
    };
    cut.split('\n')
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn wake(deps: Deps<'_>, woken: Woken) -> Outcome<()> {
    let Woken {
        item,
        trial,
        event,
        step,
        result,
        detail,
        run_id,
    } = woken;
    // The conversation is gone: deleting one discards its trials, so this is a trial on its way
    // out, and there is nobody to tell.
    let Some(conversation) = deps.get_item(&string(&trial, "conversationId"))? else {
        return Ok(());
    };
    let plan = deps.find("readTrialPlan", vec![field(&trial, "id")])?;
    let expected = plan
        .as_ref()
        .and_then(|plan| {
            items(get(plan, "expected"))
                .iter()
                .find(|entry| strict_eq(get(entry, "itemId"), get(&item, "id")))
        })
        .cloned();
    let failed = failed_against(event, &step, expected.as_ref());
    let round = deps.find("newestTrialRound", vec![field(&trial, "id")])?;
    let agent = deps.find("assistAgent", Vec::new())?;
    let open = matches!(get(&conversation, "archivedAt"), Some(Value::Null))
        && text(&conversation, "stepId") == Some(ASSIST_STEP);
    let expected_step = match &expected {
        Some(expected) => step_of(deps, &item, &field(expected, "stepId"))?,
        None => None,
    };
    let round_words = round.as_ref().map_or_else(String::new, |round| {
        format!(" — round {}", string(round, "number"))
    });
    let expected_words = match &expected {
        None => "none was set for this test item".to_owned(),
        Some(expected) => format!(
            "end on \"{}\"{}",
            expected_step
                .as_ref()
                .and_then(|step| get(step, "name"))
                .filter(|name| !name.is_null())
                .map_or_else(|| string(expected, "stepId"), to_string),
            if truthy(expected, "criteria") {
                format!(", and: {}", string(expected, "criteria"))
            } else {
                String::new()
            }
        ),
    };
    let at_expected = expected
        .as_ref()
        .map(|expected| strict_eq(get(&step, "id"), get(expected, "stepId")));
    let mut lines = vec![
        format!("**{}**{round_words}.", headline(event)),
        String::new(),
        format!(
            "- Item: {} \"{}\"",
            string(&item, "key"),
            string(&item, "title")
        ),
        format!("- Step: \"{}\"", string(&step, "name")),
        format!("- Result: {result}"),
        format!("- Expected outcome: {expected_words}"),
        format!("- EO's reading: {}", verdict(event, failed, at_expected)),
    ];
    if let Some(detail) = detail
        .as_ref()
        .filter(|detail| !crate::ported::js_trim(detail).is_empty())
    {
        lines.extend([String::new(), quoted(detail)]);
    }
    lines.extend([String::new(), next(event).to_owned()]);
    if agent.is_none() || !open {
        lines.extend([
            String::new(),
            if open {
                "There is no enabled system agent to wake, so nothing reads this until one is enabled.".to_owned()
            } else {
                "This conversation is closed, so no assistant turn was started for it.".to_owned()
            },
        ]);
    }
    let comment_id = deps.new_id();
    let mentions = match (&agent, open) {
        (Some(agent), true) => json!([{ "type": "agent", "agentId": agent["id"] }]),
        _ => json!([]),
    };
    comments::post_comment(
        deps.store,
        &json!({
            "id": comment_id,
            "itemId": conversation["id"],
            "author": { "type": "engine" },
            "kind": "note",
            "body": lines.join("\n"),
            "mentions": mentions,
            "parseBodyMentions": false,
        }),
    )?;
    deps.ask(
        "recordTrialOutcome",
        vec![json!({
            "trialPipelineId": trial["id"],
            "roundId": round.as_ref().map_or(Value::Null, |round| field(round, "id")),
            "itemId": item["id"],
            "event": event,
            "stepId": step["id"],
            "result": result,
            "failed": failed,
            "runId": run_id,
            "commentId": comment_id,
        })],
    )?;
    notify(deps)
}

// ── The guardrails ─────────────────────────────────────────────────

/// A guardrail that tripped, and why in words.
struct Tripped {
    guard: &'static str,
    why: String,
}

/// `startTrialRound(db, { trialPipelineId, startedBy? }, guards = readGuards(db))`.
pub fn start_trial_round(deps: Deps<'_>, input: &Value, guards: Option<&Value>) -> Outcome<Value> {
    let guards = match guards {
        Some(guards) => guards.clone(),
        None => guards::read_guards(deps.store)?,
    };
    let Some(trial) = deps.find("getTrialPipeline", vec![field(input, "trialPipelineId")])? else {
        return Ok(
            json!({ "ok": false, "problem": "That is not a trial pipeline, so no round was started.", "stop": null }),
        );
    };
    let trial_id = field(&trial, "id");
    if let Some(waiting) = deps.find("openTrialStop", vec![trial_id.clone()])? {
        return Ok(json!({
            "ok": false,
            "problem": "This draft's testing is stopped until the person answers — keep going, publish anyway or discard. No round was started.",
            "stop": waiting,
        }));
    }
    let kept_going = deps.ask("trialKeptGoing", vec![trial_id.clone()])?;
    let after_round = number(&kept_going, "afterRound");
    let listed = deps.ask("listTrialRounds", vec![trial_id.clone()])?;
    let rounds: Vec<Value> = items(Some(&listed))
        .iter()
        .filter(|round| number(round, "number") > after_round)
        .cloned()
        .collect();
    let mut tripped = rounds_tripped(&rounds, &guards);
    if tripped.is_none() {
        tripped = budget_tripped(deps, &trial, &field(&kept_going, "at"), &guards)?;
    }
    if tripped.is_none() {
        tripped = repeated_tripped(deps, &trial, &rounds, &guards)?;
    }
    if let Some(tripped) = tripped {
        let why = tripped.why.clone();
        let stop = stop_loop(deps, &trial, tripped, &rounds)?;
        return Ok(json!({
            "ok": false,
            "problem": format!("No round was started: {why}. The person has been asked whether to keep going, publish anyway or discard."),
            "stop": stop,
        }));
    }
    let started_by = get(input, "startedBy")
        .filter(|by| !by.is_null())
        .cloned()
        .unwrap_or_else(|| json!("human"));
    let round = deps.ask(
        "recordTrialRound",
        vec![json!({ "trialPipelineId": trial_id, "startedBy": started_by })],
    )?;
    Ok(json!({ "ok": true, "round": round }))
}

fn rounds_tripped(rounds: &[Value], guards: &Value) -> Option<Tripped> {
    let allowed = number(guards, "trialRoundsPerDraft");
    #[expect(clippy::cast_precision_loss, reason = "a count of rounds")]
    let count = rounds.len() as f64;
    if count < allowed {
        return None;
    }
    Some(Tripped {
        guard: "rounds",
        why: format!(
            "{} round{} run, which is as many as one draft is allowed ({})",
            rounds.len(),
            if rounds.len() == 1 { " has" } else { "s have" },
            string(guards, "trialRoundsPerDraft")
        ),
    })
}

/// `` `$${(value / 100).toFixed(2)}` ``.
fn cents(value: f64) -> String {
    format!("${}", to_fixed_2(value / 100.0))
}

/// `x.toFixed(2)`: the nearest of two decimals, a tie going up, as JavaScript rounds.
fn to_fixed_2(x: f64) -> String {
    if !x.is_finite() {
        return eo_js::number_to_string(x);
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let exact = format!("{:.40}", x.abs());
    let (whole, fraction) = exact.split_once('.').unwrap_or((&exact, ""));
    let digits: Vec<u8> = fraction.bytes().map(|digit| digit - b'0').collect();
    let mut kept: Vec<u8> = whole
        .bytes()
        .map(|digit| digit - b'0')
        .chain(digits.iter().take(2).copied())
        .collect();
    if digits.get(2).copied().unwrap_or(0) >= 5 {
        let mut carry = true;
        for digit in kept.iter_mut().rev() {
            if !carry {
                break;
            }
            *digit += 1;
            carry = *digit == 10;
            if carry {
                *digit = 0;
            }
        }
        if carry {
            kept.insert(0, 1);
        }
    }
    let split = kept.len() - 2;
    let text: String = kept.iter().map(|digit| char::from(b'0' + digit)).collect();
    let negative_zero = text.bytes().all(|digit| digit == b'0');
    format!(
        "{}{}.{}",
        if negative_zero { "" } else { sign },
        &text[..split],
        &text[split..]
    )
}

fn budget_tripped(
    deps: Deps<'_>,
    trial: &Value,
    since: &Value,
    guards: &Value,
) -> Outcome<Option<Tripped>> {
    let Some(budget) = get(guards, "trialBudgetCentsPerDraft").filter(|budget| !budget.is_null())
    else {
        return Ok(None);
    };
    let budget = eo_js::Js::of(budget).to_number();
    let spent = deps.ask(
        "trialSpendCentsSince",
        vec![field(trial, "id"), since.clone()],
    )?;
    let spent = eo_js::Js::of(&spent).to_number();
    if spent < budget {
        return Ok(None);
    }
    Ok(Some(Tripped {
        guard: "budget",
        why: format!(
            "testing this draft has cost {}, and its budget is {}",
            cents(spent),
            cents(budget)
        ),
    }))
}

/// The failures of one round: each item's newest outcome in it, where that is a failure.
fn failures_in(outcomes: &[Value], round_id: &Value) -> Vec<Value> {
    let mut newest: Vec<(Value, Value)> = Vec::new();
    for outcome in outcomes {
        if !strict_eq(get(outcome, "roundId"), Some(round_id)) {
            continue;
        }
        let item_id = field(outcome, "itemId");
        match newest.iter_mut().find(|(held, _)| *held == item_id) {
            Some((_, held)) => *held = outcome.clone(),
            None => newest.push((item_id, outcome.clone())),
        }
    }
    newest
        .into_iter()
        .map(|(_, outcome)| outcome)
        .filter(|outcome| truthy(outcome, "failed"))
        .collect()
}

fn failure_key(outcome: &Value) -> String {
    format!(
        "{}\u{0}{}",
        string(outcome, "stepId"),
        string(outcome, "result")
    )
}

fn step_name(deps: Deps<'_>, step_id: &Value) -> Outcome<String> {
    Ok(deps
        .find("getStep", vec![step_id.clone()])?
        .and_then(|step| get(&step, "name").filter(|name| !name.is_null()).cloned())
        .map_or_else(|| to_string(step_id), |name| to_string(&name)))
}

fn repeated_tripped(
    deps: Deps<'_>,
    trial: &Value,
    rounds: &[Value],
    guards: &Value,
) -> Outcome<Option<Tripped>> {
    if !truthy(guards, "trialStopOnRepeatedFailure") || rounds.len() < 2 {
        return Ok(None);
    }
    let outcomes = deps.ask("listTrialOutcomes", vec![field(trial, "id")])?;
    let outcomes = items(Some(&outcomes));
    let before = &rounds[rounds.len() - 2];
    let last = &rounds[rounds.len() - 1];
    let earlier: Vec<String> = failures_in(outcomes, &field(before, "id"))
        .iter()
        .map(failure_key)
        .collect();
    let Some(again) = failures_in(outcomes, &field(last, "id"))
        .into_iter()
        .find(|outcome| earlier.contains(&failure_key(outcome)))
    else {
        return Ok(None);
    };
    let step = step_name(deps, &field(&again, "stepId"))?;
    Ok(Some(Tripped {
        guard: "repeated_failure",
        why: format!(
            "\"{step}\" failed with the same result ({}) in rounds {} and {}, so the change between them did not reach it",
            string(&again, "result"),
            string(before, "number"),
            string(last, "number")
        ),
    }))
}

fn stop_loop(deps: Deps<'_>, trial: &Value, tripped: Tripped, rounds: &[Value]) -> Outcome<Value> {
    let name = deps
        .find("getPipeline", vec![field(trial, "id")])?
        .and_then(|pipeline| {
            get(&pipeline, "name")
                .filter(|name| !name.is_null())
                .cloned()
        })
        .map_or_else(|| "this draft".to_owned(), |name| to_string(&name));
    let mut lines = vec![
        format!("**Testing \"{name}\" has stopped**: {}.", tripped.why),
        String::new(),
    ];
    lines.extend(still_failing(deps, trial, rounds)?);
    lines.extend([
        String::new(),
        "Keep going, publish anyway, or discard?".into(),
        "- **Keep going** — the assistant carries on, and these guardrails count again from your answer.".into(),
        "- **Publish anyway** — the assistant brings the publish card, which says which test items did not end where they were expected to.".into(),
        "- **Discard** — the trial and its test items are deleted. The pipeline it would replace is unchanged.".into(),
    ]);
    let comment_id = deps.new_id();
    comments::post_comment(
        deps.store,
        &json!({
            "id": comment_id,
            "itemId": trial["conversationId"],
            "author": { "type": "engine" },
            "kind": "escalation",
            "body": lines.join("\n"),
            "mentions": [{ "type": "human" }],
            "parseBodyMentions": false,
            "options": TRIAL_STOP_CHOICES,
        }),
    )?;
    deps.ask(
        "recordTrialStop",
        vec![json!({ "trialPipelineId": trial["id"], "guard": tripped.guard, "commentId": comment_id })],
    )
}

/// What still fails, from the newest round that has anything to say.
fn still_failing(deps: Deps<'_>, trial: &Value, rounds: &[Value]) -> Outcome<Vec<String>> {
    let outcomes = deps.ask("listTrialOutcomes", vec![field(trial, "id")])?;
    let outcomes = items(Some(&outcomes));
    let Some(round) = rounds.iter().rev().find(|round| {
        outcomes
            .iter()
            .any(|outcome| strict_eq(get(outcome, "roundId"), get(round, "id")))
    }) else {
        return Ok(vec![
            "No test item has ended in a round yet, so nothing is known to fail.".into(),
        ]);
    };
    let failures = failures_in(outcomes, &field(round, "id"));
    if failures.is_empty() {
        return Ok(vec![format!(
            "Nothing failed in round {}.",
            string(round, "number")
        )]);
    }
    let plan = deps.find("readTrialPlan", vec![field(trial, "id")])?;
    let mut expected_for: Vec<(Value, Value)> = Vec::new();
    for entry in plan
        .as_ref()
        .map(|plan| items(get(plan, "expected")))
        .unwrap_or_default()
    {
        let item_id = field(entry, "itemId");
        match expected_for.iter_mut().find(|(held, _)| *held == item_id) {
            Some((_, held)) => *held = entry.clone(),
            None => expected_for.push((item_id, entry.clone())),
        }
    }
    let mut lines = vec![format!(
        "What still fails, as of round {}:",
        string(round, "number")
    )];
    for outcome in failures {
        let label = match deps.get_item(&string(&outcome, "itemId"))? {
            Some(item) => format!("{} \"{}\"", string(&item, "key"), string(&item, "title")),
            None => string(&outcome, "itemId"),
        };
        let step = step_name(deps, &field(&outcome, "stepId"))?;
        let item_id = field(&outcome, "itemId");
        let wanted = match expected_for.iter().find(|(held, _)| *held == item_id) {
            Some((_, expected)) => format!(
                " — expected to end on \"{}\"",
                step_name(deps, &field(expected, "stepId"))?
            ),
            None => String::new(),
        };
        lines.push(format!(
            "- {label}: \"{step}\", {}{wanted}",
            string(&outcome, "result")
        ));
    }
    Ok(lines)
}

/// `agentStopAnswerRefusal(db, parentId)`: only the person answers a stop on testing a draft.
pub fn agent_stop_answer_refusal(deps: Deps<'_>, parent_id: Option<&Value>) -> Outcome<Value> {
    let Some(parent_id) = parent_id.filter(|id| !id.is_null()) else {
        return Ok(Value::Null);
    };
    if deps
        .find("trialStopByComment", vec![parent_id.clone()])?
        .is_none()
    {
        return Ok(Value::Null);
    }
    Ok(json!(
        "Only the person can answer a stop on testing a draft — keep going, publish anyway or discard. Nothing was posted; ask them in the conversation."
    ))
}

/// What answering a stop leaves for W7d: discarding the trial (`discardTrial`, asynchronous), and
/// the note saying how that went.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscardAsked {
    pub trial_pipeline_id: Value,
    pub name: String,
    /// The trial's conversation, where the note on how the discard went is posted.
    pub conversation_id: Value,
    /// The stop the person answered, which a note that does not wake the assistant is filed under.
    pub stop_comment_id: Value,
}

/// `answerTrialStop`'s note: in the trial's conversation, waking the assistant (`wakes`) or filed
/// under the stop.
fn stop_note(
    deps: Deps<'_>,
    conversation_id: &Value,
    stop_comment_id: &Value,
    body: String,
    wakes: bool,
) -> Outcome<()> {
    let agent = if wakes {
        deps.find("assistAgent", Vec::new())?
    } else {
        None
    };
    let mut comment = Map::new();
    comment.insert("itemId".into(), conversation_id.clone());
    if !wakes {
        comment.insert("parentId".into(), stop_comment_id.clone());
    }
    comment.insert("author".into(), json!({ "type": "engine" }));
    comment.insert("kind".into(), json!("note"));
    comment.insert("body".into(), json!(body));
    comment.insert(
        "mentions".into(),
        agent.map_or_else(
            || json!([]),
            |agent| json!([{ "type": "agent", "agentId": agent["id"] }]),
        ),
    );
    comment.insert("parseBodyMentions".into(), json!(false));
    comments::post_comment(deps.store, &Value::Object(comment))?;
    notify(deps)
}

/// The note `answerTrialStop` posts once the discard it asked for (`discardTrial`) has answered
/// (`Ok`, its `{ ok, deletedItemIds | problem }`) or thrown (`Err`) (rust/W8.md C3).
pub fn trial_discarded(
    deps: Deps<'_>,
    asked: &DiscardAsked,
    discarded: Result<&Value, &str>,
) -> Outcome<()> {
    let (body, wakes) = match discarded {
        Ok(answer) if field(answer, "ok") == json!(true) => {
            let count = field(answer, "deletedItemIds")
                .as_array()
                .map_or(0, Vec::len);
            (
                format!(
                    "**The person chose to discard \"{}\".** The trial and its {count} test item{} have been deleted; the pipeline it would have replaced is unchanged.",
                    asked.name,
                    if count == 1 { "" } else { "s" }
                ),
                true,
            )
        }
        Ok(answer) => (
            format!(
                "The person chose to discard this trial, and it could not be: {}",
                to_string(&field(answer, "problem"))
            ),
            false,
        ),
        Err(error) => (
            format!("The person chose to discard this trial, and discarding it failed: {error}"),
            false,
        ),
    };
    stop_note(
        deps,
        &asked.conversation_id,
        &asked.stop_comment_id,
        body,
        wakes,
    )
}

/// `answerTrialStop(db, deps, reply)`: the person's answer to a stop. `can_discard` is whether the
/// loop was given what discarding takes (`deps.attachmentStorage`); where it was and the answer is
/// Discard, the discard is returned for W7d to make.
pub fn answer_trial_stop(
    deps: Deps<'_>,
    can_discard: bool,
    reply: &Value,
) -> Outcome<Option<DiscardAsked>> {
    if matches!(get(reply, "parentId"), Some(Value::Null)) {
        return Ok(None);
    }
    let parent_id = get(reply, "parentId")
        .cloned()
        .unwrap_or_else(eo_js::undefined_value);
    let Some(stop) = deps.find("trialStopByComment", vec![parent_id])? else {
        return Ok(None);
    };
    let Some(trial) = deps.find("getTrialPipeline", vec![field(&stop, "trialPipelineId")])? else {
        return Ok(None);
    };
    let note = |body: String, wakes: bool| -> Outcome<()> {
        stop_note(
            deps,
            &field(&trial, "conversationId"),
            &field(&stop, "commentId"),
            body,
            wakes,
        )
    };
    if !matches!(get(&stop, "answeredAt"), Some(Value::Null)) {
        note(
            format!(
                "This stop was already answered with \"{}\", so nothing more was done.",
                string(&stop, "choice")
            ),
            false,
        )?;
        return Ok(None);
    }
    let choice = core_trialplan_rs::port::trial_stop_choice_of(string(reply, "body"))
        .map_err(crate::core::memory::js::thrown)?;
    let Some(choice) = choice.as_str().map(str::to_owned) else {
        note(
            format!(
                "That is not one of the answers, so testing is still stopped. Answer {}.",
                TRIAL_STOP_CHOICES
                    .iter()
                    .map(|option| format!("\"{option}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            false,
        )?;
        return Ok(None);
    };
    deps.ask("answerTrialStops", vec![field(&trial, "id"), json!(choice)])?;
    let name = deps
        .find("getPipeline", vec![field(&trial, "id")])?
        .and_then(|pipeline| {
            get(&pipeline, "name")
                .filter(|name| !name.is_null())
                .cloned()
        })
        .map_or_else(|| "the draft".to_owned(), |name| to_string(&name));
    match choice.as_str() {
        "Keep going" => {
            note(
                format!(
                    "**The person chose to keep going** with testing \"{name}\". The guardrails count again from now: rounds, the draft's spend and repeated failures. Change the draft and start the next round."
                ),
                true,
            )?;
            Ok(None)
        }
        "Publish anyway" => {
            note(
                format!(
                    "**The person chose to publish \"{name}\" anyway.** Bring the publish card — return `{{ \"kind\": \"trialPublish\" }}` — and say plainly which test items did not end where they were expected to."
                ),
                true,
            )?;
            Ok(None)
        }
        _ if !can_discard => {
            note("The person chose to discard this trial, and it could not be discarded here. Discard it from the conversation instead.".into(), false)?;
            Ok(None)
        }
        _ => Ok(Some(DiscardAsked {
            trial_pipeline_id: field(&trial, "id"),
            name,
            conversation_id: field(&trial, "conversationId"),
            stop_comment_id: field(&stop, "commentId"),
        })),
    }
}
