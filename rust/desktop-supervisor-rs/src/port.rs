//! The Rust port of the pure exports of `apps/desktop/src/main/supervisor/`: the attempt
//! limit's stop (`attemptLimit.ts`), what each dispatch blocker means in words
//! (`dispatchBlockers.ts`), the busy-item refusal (`itemLock.ts`), the blocked-runtime notes and
//! messages (`runtimeBlocks.ts`) and the human-comment watermark (`stepAttribution.ts`).
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. The rest of the directory (the
//! supervisor, the item lock's closures, the step attribution object) stays in TypeScript.
//!
//! `new Date(ms).toLocaleTimeString()` and `toLocaleString()` are written out for the zone and
//! locale EO's main process runs the recording in (UTC, `en-US`), for numeric instants only.

#![forbid(unsafe_code)]

/// `describeQuotaReset`, `quotaResetAt` and `quotaWindowPhrase`, as `rust/core-quota-rs` ports
/// them.
#[path = "../../core-quota-rs/src/port.rs"]
pub mod quota;

use eo_js::{Js, Kind, gt, lt, number_to_string, sort, undefined_value};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------
// JS semantics this unit needs beyond eo_js.

/// `${value}`: a template literal's `ToString`.
fn t(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// `value ?? fallback`, as a string for a template literal.
fn or(value: &Js<'_>, fallback: &str) -> String {
    if value.is_nullish() {
        fallback.into()
    } else {
        t(value)
    }
}

/// JS `a <= b`: false when either side is NaN.
fn le(a: &Js<'_>, b: &Js<'_>) -> bool {
    fn prim<'v>(v: &Js<'v>) -> Js<'v> {
        match v.kind() {
            Kind::Array(_) | Kind::Object(_) => Js::owned(Value::String(v.to_js_string())),
            _ => v.clone(),
        }
    }
    let (pa, pb) = (prim(a), prim(b));
    if let (Kind::String(x), Kind::String(y)) = (pa.kind(), pb.kind()) {
        return x <= y;
    }
    pa.to_number() <= pb.to_number()
}

/// `Array.prototype.join(sep)` over JSON elements: `null` and `undefined` join as "".
fn join(items: &[Value], sep: &str) -> String {
    items
        .iter()
        .map(|v| or(&Js::of(v), ""))
        .collect::<Vec<_>>()
        .join(sep)
}

/// `new Date(value)`'s time value, after `TimeClip`. A string (or an object, which becomes one)
/// would be parsed by `Date.parse`; that is not ported, and reads as an invalid date.
fn time_value(value: &Js<'_>) -> f64 {
    let n = match value.kind() {
        Kind::Undefined | Kind::String(_) | Kind::Array(_) | Kind::Object(_) => f64::NAN,
        _ => value.to_number(),
    };
    if !n.is_finite() || n.abs() > 8.64e15 {
        return f64::NAN;
    }
    n.trunc() + 0.0
}

/// The UTC calendar fields of a clipped time value: Howard Hinnant's `civil_from_days`.
fn civil(t: f64) -> (i64, i64, i64, i64, i64, i64) {
    #[expect(clippy::cast_possible_truncation, reason = "time-clipped to ±8.64e15")]
    let t = t as i64;
    let (days, ms) = (t.div_euclid(86_400_000), t.rem_euclid(86_400_000));
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    (year, month, day, h, m, s)
}

/// `new Date(value).toLocaleTimeString()` in `en-US`, UTC: "3:04:05 PM".
fn locale_time(value: &Js<'_>) -> String {
    let at = time_value(value);
    if at.is_nan() {
        return "Invalid Date".into();
    }
    let (_, _, _, h, m, s) = civil(at);
    let twelve = if h % 12 == 0 { 12 } else { h % 12 };
    let half = if h < 12 { "AM" } else { "PM" };
    format!("{twelve}:{m:02}:{s:02} {half}")
}

/// `new Date(value).toLocaleString()` in `en-US`, UTC: "10/20/2026, 9:00:00 AM". ICU writes
/// the era's year with no era, so the year before 1 is 1 again.
fn locale_string(value: &Js<'_>) -> String {
    let at = time_value(value);
    if at.is_nan() {
        return "Invalid Date".into();
    }
    let (year, month, day, ..) = civil(at);
    let year = if year <= 0 { 1 - year } else { year };
    format!("{month}/{day}/{year}, {}", locale_time(value))
}

// ---------------------------------------------------------------------------------------------
// attemptLimit.ts

/// Port of `attemptLimitStop` (`apps/desktop/src/main/supervisor/attemptLimit.ts:11`).
pub fn attempt_limit_stop(
    prior_attempts: f64,
    action: String,
    limit: f64,
) -> Result<String, String> {
    Ok(format!(
        "Stopped after {} attempt(s) in this \"{action}\" initiation (limit: {}). Reply to start a new initiation.",
        number_to_string(prior_attempts),
        number_to_string(limit)
    ))
}

/// `\d+` at the start of `s`: the rest after the digits, when there is at least one.
fn digits(s: &str) -> Option<&str> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    (n > 0).then(|| &s[n..])
}

/// Port of `isAttemptLimitStop` (`apps/desktop/src/main/supervisor/attemptLimit.ts:18`):
/// `/^Stopped after \d+ attempt\(s\) in this ".*" initiation \(limit: \d+\)\./`, where `.`
/// matches anything but a line terminator.
pub fn is_attempt_limit_stop(body: String) -> Result<bool, String> {
    let Some(rest) = body
        .strip_prefix("Stopped after ")
        .and_then(digits)
        .and_then(|r| r.strip_prefix(" attempt(s) in this \""))
    else {
        return Ok(false);
    };
    let line = rest
        .find(['\n', '\r', '\u{2028}', '\u{2029}'])
        .unwrap_or(rest.len());
    let tail = |s: &str| {
        s.strip_prefix("\" initiation (limit: ")
            .and_then(digits)
            .is_some_and(|r| r.starts_with(")."))
    };
    Ok(rest
        .char_indices()
        .map(|(i, _)| i)
        .chain([rest.len()])
        .take_while(|&i| i <= line)
        .any(|i| tail(&rest[i..])))
}

// ---------------------------------------------------------------------------------------------
// itemLock.ts

/// The condition itself, said once: what "blocked by an active run" means in words.
const ITEM_BUSY_REASON: &str = "an agent is working on it right now";

fn busy_refusal(action: &str, interrupt: &Js<'_>) -> Result<String, String> {
    let remedy = if interrupt.truthy() {
        format!(
            "Call {} again with cancelActiveRun: true to interrupt that agent and discard what it has not finished, or wait for the run to end and try again.",
            t(&interrupt.get("tool")?)
        )
    } else {
        "Wait for the run to end and try again.".into()
    };
    Ok(format!(
        "EO did not {action}: {ITEM_BUSY_REASON}. {remedy} Nothing has changed."
    ))
}

/// Port of `blockedByActiveRunRefusal` (`apps/desktop/src/main/supervisor/itemLock.ts:138`).
pub fn blocked_by_active_run_refusal(action: String, interrupt: Value) -> Result<String, String> {
    busy_refusal(&action, &Js::of(&interrupt))
}

// ---------------------------------------------------------------------------------------------
// dispatchBlockers.ts

/// A sentence pair: the condition, as the tail of "... : <condition>.", and the fix.
type Words = (String, String);

fn words(condition: impl Into<String>, fix: impl Into<String>) -> Option<Words> {
    Some((condition.into(), fix.into()))
}

/// Port of `gateRefusalLine` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:33`).
/// Undefined for a refusal it has no case for, as the switch falls out.
pub fn gate_refusal_line(refusal: Value) -> Result<Value, String> {
    let refusal = Js::of(&refusal);
    let kind = refusal.get("kind")?;
    Ok(if kind.is_str("dependency_pull_request_pending") {
        Value::from(format!(
            "Waits for {} to open its pull request",
            t(&refusal.get("dependencyKey")?)
        ))
    } else if kind.is_str("no_acceptance_criteria") {
        Value::from("Declares no acceptance criteria to review against")
    } else {
        undefined_value()
    })
}

fn touches_line(blocker: &Js<'_>) -> Result<String, String> {
    let (path, holder_path) = (blocker.get("path")?, blocker.get("holderPath")?);
    let holder = t(&blocker.get("holderKey")?);
    Ok(if path.strict_eq(&holder_path) {
        format!("Waits for {holder}, which also changes {}", t(&path))
    } else {
        format!(
            "Waits for {holder}, which changes {} (this changes {})",
            t(&holder_path),
            t(&path)
        )
    })
}

/// Port of `touchesHoldLine` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:81`).
pub fn touches_hold_line(blocker: Value) -> Result<String, String> {
    touches_line(&Js::of(&blocker))
}

fn gate_words_of(blocker: &Js<'_>) -> Result<Option<String>, String> {
    if !blocker.get("wait")?.is_str("reached") {
        return Ok(None);
    }
    let gate = or(
        &blocker.get("gateStepName")?,
        "a step its pipeline no longer has",
    );
    Ok(Some(format!(
        "Waits for {} to reach {gate} (now at {})",
        t(&blocker.get("dependencyKey")?),
        or(&blocker.get("nowAt")?, "no step")
    )))
}

/// Port of `gateWords` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:107`).
pub fn gate_words(blocker: Value) -> Result<Option<String>, String> {
    gate_words_of(&Js::of(&blocker))
}

/// Port of `namesInWords` (`dispatchBlockers.ts:183`): "A", "A and B", "A, B and C".
fn names_in_words(names: &Js<'_>) -> Result<String, String> {
    let length = names.get("length")?;
    if length.strict_eq(&Js::owned(json!(0))) {
        return Ok("agents on this ticket".into());
    }
    if length.strict_eq(&Js::owned(json!(1))) {
        // `names[0]`, a string's first unit included.
        return Ok(match names.kind() {
            Kind::String(u) => String::from_utf16_lossy(&u[..1]),
            _ => t(&names.get("0")?),
        });
    }
    let Kind::Array(all) = names.kind() else {
        return Err("TypeError: names.slice(...).join is not a function".into());
    };
    let last = all.last().map_or(Js::UNDEFINED, Js::of);
    Ok(match all.split_last() {
        Some((_, head)) => format!("{} and {}", join(head, ", "), t(&last)),
        None => format!(" and {}", t(&last)),
    })
}

fn time_words(at: &Js<'_>, long: bool) -> String {
    if long {
        locale_string(at)
    } else {
        locale_time(at)
    }
}

/// Port of `agentUnavailableWords` (`dispatchBlockers.ts:362`).
fn agent_unavailable_words(blocker: &Js<'_>) -> Result<Option<Words>, String> {
    let name = or(&blocker.get("agentName")?, "the agent it names");
    let why = blocker.get("why")?;
    let another = "Choose another agent on the step.";
    let named = |what: &str| format!("{name}, the agent this step names, {what}");
    Ok(if why.is_str("disabled") {
        words(
            named("is disabled"),
            format!("Enable {name} in Agents, or choose another agent on the step."),
        )
    } else if why.is_str("archived") {
        words(named("has been archived"), another)
    } else if why.is_str("deleted") {
        words(named("has been deleted"), another)
    } else if why.is_str("missing") {
        words(
            "the agent this step names is not on this installation",
            another,
        )
    } else if why.is_str("other_project") {
        words(
            named("works for another project than this ticket's"),
            "Choose an agent of this ticket's project, or a global one, on the step.",
        )
    } else if why.is_str("preview_only") {
        words(named("runs previews only"), another)
    } else {
        None
    })
}

/// The `watching` and `watch_held` cases of `blockerWords`.
fn watch_words(blocker: &Js<'_>, held: bool) -> Result<Option<Words>, String> {
    const OUTSIDE: &str = "this step keeps checking on something outside EO";
    if held {
        return Ok(if blocker.get("reason")?.is_str("offline") {
            words(
                format!(
                    "{OUTSIDE}, and EO is offline, so it does not check until the connection is back"
                ),
                "Nothing to do: it checks again by itself once EO is online.",
            )
        } else {
            words(
                format!(
                    "{OUTSIDE}, and the computer has just woken, so it waits until {} for the network to come back before it checks",
                    time_words(&blocker.get("until")?, false)
                ),
                "Nothing to do: it checks once by itself then.",
            )
        });
    }
    let give_up = blocker.get("giveUpAt")?;
    let next = blocker.get("nextCheckAt")?;
    Ok(if !give_up.is_null() && le(&give_up, &next) {
        words(
            format!(
                "{OUTSIDE}; its next check would be at {}, but it gives up first, at {}, and will not check again before then",
                time_words(&next, true),
                time_words(&give_up, true)
            ),
            "Nothing to do until then: when it gives up it stops and asks you itself.",
        )
    } else {
        words(
            format!(
                "{OUTSIDE}, and its next check is at {}",
                time_words(&next, true)
            ),
            "Nothing to do: it checks again by itself then, and moves on as soon as a check has a result.",
        )
    })
}

/// The cases of `blockerWords` that name a step and who could run it again.
fn rerun_words(blocker: &Js<'_>, moved: bool) -> Result<Option<Words>, String> {
    let at = t(&blocker.get(if moved { "nowAt" } else { "stepName" })?);
    let condition = if moved {
        format!("this ticket has moved to \"{at}\" since you asked")
    } else {
        format!("\"{at}\" has been reconfigured since you asked")
    };
    let rerun_with = blocker.get("rerunWith")?;
    let fix = match (rerun_with.is_null(), moved) {
        (true, true) => {
            "Nothing there is an agent's to run, so there is no step to hand back.".into()
        }
        (true, false) => {
            "Nothing there is an agent's to run any more, so there is no step to hand back.".into()
        }
        (false, true) => format!(
            "Mention {} if you want \"{at}\" run instead.",
            t(&rerun_with)
        ),
        (false, false) => format!(
            "Mention {} if you want \"{at}\" run as it stands now.",
            t(&rerun_with)
        ),
    };
    Ok(words(condition, fix))
}

/// Port of `blockerWords`' switch (`dispatchBlockers.ts:210`): `None` where it falls out.
fn blocker_words_of(blocker: &Js<'_>) -> Result<Option<Words>, String> {
    let kind = blocker.get("kind")?;
    let kind = kind.as_string();
    let field = |key: &str| blocker.get(key).map(|v| t(&v));
    Ok(match kind.as_deref().unwrap_or("") {
        "step_reassigned" => rerun_words(blocker, false)?,
        "step_moved" => rerun_words(blocker, true)?,
        "agent_disabled" => {
            let name = field("agentName")?;
            words(
                format!("{name} is switched off"),
                format!("Enable {name} in Settings."),
            )
        }
        "agent_archived" => words(
            format!("{} has been archived", field("agentName")?),
            format!(
                "Archiving is one way, so choose another agent on the step, or mention another \"{}\" agent.",
                field("role")?
            ),
        ),
        "mention_depth" => words(
            format!(
                "{} have mentioned each other {} time(s) here since anybody else said anything, and the limit is {}",
                names_in_words(&blocker.get("agents")?)?,
                field("hops")?,
                field("cap")?
            ),
            "Say something on this ticket and they can carry on from there.",
        ),
        "paused" => words("EO is paused", "Resume the engine."),
        "project_archived" => {
            let name = field("projectName")?;
            words(
                format!("its project, \"{name}\", is archived"),
                format!(
                    "Restore \"{name}\" in Settings → Projects and it carries on from this step."
                ),
            )
        }
        "held" => words("this ticket is on hold", "Resume it."),
        "retry_backoff" => words(
            format!(
                "its last run here failed, and EO waits until {} before trying again",
                time_words(&blocker.get("until")?, false)
            ),
            "Nothing to do: it is tried again by itself then.",
        ),
        "watching" => watch_words(blocker, false)?,
        "watch_held" => watch_words(blocker, true)?,
        "route_limit" => words(
            format!(
                "it came here by \"{}\" → {}, which has been taken {} times {}, and that route's limit is {}",
                field("fromStepName")?,
                field("label")?,
                field("count")?,
                if blocker.get("since")?.is_null() {
                    "since this ticket was filed"
                } else {
                    "since anybody last commented on it"
                },
                field("limit")?
            ),
            "Comment on it — narrow what it has to do, or say it should carry on — and it carries on from your comment.",
        ),
        "awaiting_input" => words(
            "the last run here is waiting for an answer from you",
            "Answer it above and this step carries on by itself.",
        ),
        "open_dependency" => match gate_words_of(blocker)? {
            None => words(
                "this ticket is waiting on another that has not finished",
                "Finish that ticket, or remove the dependency.",
            ),
            Some(gate) => {
                let mut units = gate.encode_utf16();
                let first = units.next().map(|u| String::from_utf16_lossy(&[u]));
                words(
                    format!(
                        "it {}{}",
                        first.unwrap_or_default().to_lowercase(),
                        String::from_utf16_lossy(&units.collect::<Vec<_>>())
                    ),
                    format!(
                        "Nothing to do: it carries on by itself once {} gets there or finishes. Or remove the dependency.",
                        field("dependencyKey")?
                    ),
                )
            }
        },
        "touches_overlap" => {
            let (path, holder_path) = (blocker.get("path")?, blocker.get("holderPath")?);
            let holder = field("holderKey")?;
            let condition = if path.strict_eq(&holder_path) {
                format!(
                    "{holder} is already under way and also changes {}, so this waits rather than collide with it",
                    t(&path)
                )
            } else {
                format!(
                    "{holder} is already under way and changes {}, which overlaps {} here, so this waits rather than collide with it",
                    t(&holder_path),
                    t(&path)
                )
            };
            words(
                condition,
                format!(
                    "Nothing to do: it starts by itself once {} finishes. If it will not change that path after all, take it out of this ticket's touches.",
                    field("holderKey")?
                ),
            )
        }
        "no_agent" => words(
            "this step names no agent, so nobody can run it",
            "Choose an agent for the step.",
        ),
        "agent_unavailable" => agent_unavailable_words(blocker)?,
        "dependency_pull_request_pending" => {
            let key = field("dependencyKey")?;
            words(
                format!(
                    "its branch is built on {key}'s, so it waits for {key} to open its pull request"
                ),
                format!(
                    "Nothing to do: it opens its own once {key} has one, or once {key} finishes."
                ),
            )
        }
        "no_acceptance_criteria" => words(
            "this ticket declares no acceptance criteria, so a review would have nothing to judge it against",
            "Add at least one — `ticket_update` takes them on any type, and the ticket screen edits them.",
        ),
        "unknown_step" | "step_not_dispatchable" => words(
            "this ticket is not sitting on a step an agent is dispatched at",
            "Move it to one.",
        ),
        _ => None,
    })
}

/// `const { condition, fix } = blockerWords(blocker)`: throws where the switch fell out.
fn condition_and_fix(blocker: &Js<'_>) -> Result<Words, String> {
    blocker_words_of(blocker)?.ok_or_else(|| {
        "TypeError: Cannot destructure property 'condition' of 'blockerWords(...)' as it is undefined."
            .into()
    })
}

/// Any JS value as a result. A type of its own only so that the generated binary wire writes
/// it as a dynamic value, which carries `undefined` (the `{"$undefined": true}` marker) as
/// `undefined` where the object schema of `blockerWords`' type would write the marker object.
#[derive(Debug, PartialEq)]
pub struct JsAny(pub Value);

impl serde::Serialize for JsAny {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

/// Port of `blockerWords` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:210`).
pub fn blocker_words(blocker: Value) -> Result<JsAny, String> {
    Ok(JsAny(match blocker_words_of(&Js::of(&blocker))? {
        Some((condition, fix)) => json!({ "condition": condition, "fix": fix }),
        None => undefined_value(),
    }))
}

/// Port of `unrunnableStepNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:415`).
pub fn unrunnable_step_note(step_name: String, blocker: Value) -> Result<String, String> {
    let (condition, fix) = condition_and_fix(&Js::of(&blocker))?;
    Ok(format!(
        "Nothing will run \"{step_name}\" for this ticket: {condition}. {fix} It is not handed to another agent of the same kind."
    ))
}

/// Port of `rerunRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:429`).
pub fn rerun_refusal(step: Value, blocker: Value) -> Result<String, String> {
    let blocker = Js::of(&blocker);
    let action = format!(
        "run \"{}\" again as you asked",
        t(&Js::of(&step).get("name")?)
    );
    let kind = blocker.get("kind")?;
    if kind.is_str("run_active") {
        return busy_refusal(&action, &Js::UNDEFINED);
    }
    let (condition, fix) = condition_and_fix(&blocker)?;
    let kind = blocker.get("kind")?;
    let says_who = [
        "step_moved",
        "step_reassigned",
        "agent_archived",
        "mention_depth",
    ]
    .iter()
    .any(|k| kind.is_str(k));
    let tail = if says_who { "" } else { " Then ask again." };
    Ok(format!(
        "EO did not {action}: {condition}. {fix}{tail} Nothing has changed."
    ))
}

fn holding_note(step_name: &str, blocker: &Value) -> Result<String, String> {
    let (condition, fix) = condition_and_fix(&Js::of(blocker))?;
    Ok(format!("Holding \"{step_name}\": {condition}. {fix}"))
}

/// Port of `pullRequestHoldNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:455`).
pub fn pull_request_hold_note(step_name: String, blocker: Value) -> Result<String, String> {
    holding_note(&step_name, &blocker)
}

/// Port of `touchesHoldNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:465`).
pub fn touches_hold_note(step_name: String, blocker: Value) -> Result<String, String> {
    holding_note(&step_name, &blocker)
}

/// `EO did not <did>: <condition>, so nothing dispatches it. <fix> Nothing has changed.`
fn not_dispatched(did: &str, blocker: &Value) -> Result<String, String> {
    let (condition, fix) = condition_and_fix(&Js::of(blocker))?;
    Ok(format!(
        "EO did not {did}: {condition}, so nothing dispatches it. {fix} Nothing has changed."
    ))
}

/// Port of `archivedAgentRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:489`).
pub fn archived_agent_refusal(blocker: Value, did: String) -> Result<String, String> {
    not_dispatched(&did, &blocker)
}

/// Port of `outOfProjectCondition` (`dispatchBlockers.ts:509`).
fn out_of_project_condition(words: &Value) -> Result<String, String> {
    let words = Js::of(words);
    let agent_name = words.destructure("agentName")?;
    let agent_project = words.destructure("agentProject")?;
    let item_project = words.destructure("itemProject")?;
    let place = if item_project.is_null() {
        "this ticket belongs to no project".into()
    } else {
        format!("this ticket is on \"{}\"", t(&item_project))
    };
    Ok(format!(
        "{} works for the \"{}\" project only, and {place}",
        t(&agent_name),
        t(&agent_project)
    ))
}

/// Port of `outOfProjectMentionRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:525`).
pub fn out_of_project_mention_refusal(words: Value) -> Result<String, String> {
    Ok(format!(
        "EO did not answer this mention: {}. Mention an agent that works for this ticket's project, or a global one. Nothing has changed.",
        out_of_project_condition(&words)?
    ))
}

/// Port of `outOfProjectDispatchRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:537`).
pub fn out_of_project_dispatch_refusal(words: Value) -> Result<String, String> {
    Ok(format!(
        "EO did not start this run: {}, so it does not run here. Choose an agent of this ticket's project, or a global one, on the step. Nothing has changed.",
        out_of_project_condition(&words)?
    ))
}

/// Port of `outOfProjectRecoveryNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:554`).
pub fn out_of_project_recovery_note(
    words: Value,
    what: String,
    role: String,
) -> Result<String, String> {
    Ok(format!(
        "{what} is closed rather than carried on: {}. This ticket is free to carry on once its step names a \"{role}\" agent that works for its project.",
        out_of_project_condition(&words)?
    ))
}

/// Port of `mentionDepthRefusal` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:575`).
pub fn mention_depth_refusal(blocker: Value) -> Result<String, String> {
    not_dispatched("answer this mention", &blocker)
}

/// Port of `resumeOutlook` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:593`).
pub fn resume_outlook(step_name: String, blocker: Value) -> Result<String, String> {
    let blocker = Js::of(&blocker);
    if blocker.is_null() || blocker.get("kind")?.is_str("run_active") {
        return Ok("It can be picked up again from the same step.".into());
    }
    let (condition, fix) = condition_and_fix(&blocker)?;
    Ok(format!(
        "Nothing will pick it up from \"{step_name}\" yet, though: {condition}. {fix}"
    ))
}

/// Port of `stoppedByHandNote` (`apps/desktop/src/main/supervisor/dispatchBlockers.ts:624`).
pub fn stopped_by_hand_note(step_name: String, rerun_with: Value) -> Result<String, String> {
    let rerun_with = Js::of(&rerun_with);
    let ways = if rerun_with.is_null() {
        "Move the ticket, or hold it and resume it, and it is picked up again.".into()
    } else {
        format!(
            "Mention {} to hand the step back, move the ticket, or hold it and resume it — any of the three picks it up again.",
            t(&rerun_with)
        )
    };
    Ok(format!(
        "Run cancelled, and EO has stopped with it: nothing will pick \"{step_name}\" up again on its own. {ways}"
    ))
}

// ---------------------------------------------------------------------------------------------
// runtimeBlocks.ts

// recorded-literal: the constant RuntimeIdSchema from @eo/core (its enum values)
const RUNTIME_IDS: [&str; 2] = ["claude", "codex"];
/// The answer on the sign-in message that asks the runtime again.
const TRY_AGAIN_OPTION: &str = "Try again";
/// The answer on the plan-limit message that lifts the hold before the reset.
const CARRY_ON_NOW_OPTION: &str = "Carry on now";
const SIGN_IN_STOP_PREFIX: &str = "Stopped for a sign-in:";
/// What `Object.prototype` answers for a key `RUNTIMES` does not hold itself.
const PROTOTYPE_KEYS: [&str; 12] = [
    "__proto__",
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "toLocaleString",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// `RUNTIMES[runtime].label` (`main/runtimes/catalog.ts`): `None` for a key the prototype
/// answers, which has no label; a TypeError for any other key.
fn label_of(runtime: &Js<'_>) -> Result<Option<&'static str>, String> {
    match t(runtime).as_str() {
        "claude" => Ok(Some("Claude Code")),
        "codex" => Ok(Some("Codex")),
        key if PROTOTYPE_KEYS.contains(&key) => Ok(None),
        _ => Err("TypeError: Cannot read properties of undefined (reading 'label')".into()),
    }
}

/// `${runtimeLabel(runtime)}`.
fn label(runtime: &Js<'_>) -> Result<String, String> {
    Ok(label_of(runtime)?.unwrap_or("undefined").into())
}

/// Port of `runtimeOf` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:54`).
pub fn runtime_of(agent: Value) -> Result<Option<Value>, String> {
    let agent = Js::of(&agent);
    let provider = agent.get("provider")?;
    Ok(RUNTIME_IDS
        .iter()
        .find(|id| provider.is_str(id))
        .map(|id| Value::from(*id)))
}

/// Port of `runtimeLabel` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:60`).
pub fn runtime_label(runtime: Value) -> Result<Value, String> {
    Ok(label_of(&Js::of(&runtime))?.map_or_else(undefined_value, Value::from))
}

fn hold_note(runtime: &Js<'_>) -> Result<String, String> {
    let label = label(runtime)?;
    Ok(format!(
        "Waiting for {label} to be signed in on this device. {label} is not signed in, so EO is dispatching nothing to the agents that run on it. This carries on by itself once it is signed in — nobody needs to reply here."
    ))
}

/// Port of `runtimeHoldNote` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:131`).
pub fn runtime_hold_note(runtime: Value) -> Result<String, String> {
    hold_note(&Js::of(&runtime))
}

/// Port of `signInStopError` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:147`).
pub fn sign_in_stop_error(message: String) -> Result<String, String> {
    Ok(format!("{SIGN_IN_STOP_PREFIX} {message}"))
}

/// Port of `isSignInStop` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:152`).
pub fn is_sign_in_stop(error: Value) -> Result<bool, String> {
    let error = Js::of(&error);
    Ok(matches!(error.kind(), Kind::String(_))
        && error
            .as_string()
            .is_some_and(|e| e.starts_with(SIGN_IN_STOP_PREFIX)))
}

fn sign_in_stop_opening(runtime: &Js<'_>) -> Result<String, String> {
    Ok(format!(
        "This run stopped because {} needs signing in again.",
        label(runtime)?
    ))
}

/// Port of `runtimeSignInStopNote` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:161`).
pub fn runtime_sign_in_stop_note(runtime: Value, said: String) -> Result<String, String> {
    let runtime = Js::of(&runtime);
    let label = label(&runtime)?;
    Ok(format!(
        "{} Its sign-in stopped working while the run was going. This was not counted as an attempt and is not retried as a failure. EO is dispatching nothing to the agents that run on {label} until it is signed in, and this carries on by itself once it is — nobody needs to reply here.\n\nWhat {label} said: {said}",
        sign_in_stop_opening(&runtime)?
    ))
}

/// Port of `toldOfRuntimeHold` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:176`).
pub fn told_of_runtime_hold(body: String, runtime: Value) -> Result<bool, String> {
    let runtime = Js::of(&runtime);
    Ok(body == hold_note(&runtime)? || body.starts_with(&sign_in_stop_opening(&runtime)?))
}

/// Port of `listed` (`runtimeBlocks.ts:208`), over `facts.agentNames`: "" for none, then
/// "A", "A and B", "A, B and C".
fn listed(names: &Js<'_>) -> Result<String, String> {
    if names.get("length")?.strict_eq(&Js::owned(json!(0))) {
        return Ok(String::new());
    }
    let Kind::Array(all) = names.kind() else {
        return Err("TypeError: names.join is not a function".into());
    };
    let agents = match all.split_last() {
        None => String::new(),
        Some((only, [])) => join(std::slice::from_ref(only), ""),
        Some((last, head)) => format!("{} and {}", join(head, ", "), t(&Js::of(last))),
    };
    Ok(format!(" for {agents}"))
}

/// `"1 item is"` or `"<n> items are"`, and `" for <names>"`, from a message's facts.
fn waiting(facts: &Js<'_>) -> Result<(String, String), String> {
    let count = facts.get("itemCount")?;
    let items = if count.strict_eq(&Js::owned(json!(1))) {
        "1 item is".into()
    } else {
        format!("{} items are", t(&count))
    };
    Ok((items, listed(&facts.get("agentNames")?)?))
}

/// Port of `runtimeSignInMessage` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:181`).
pub fn runtime_sign_in_message(facts: Value) -> Result<Value, String> {
    let facts = Js::of(&facts);
    let label = label(&facts.get("runtime")?)?;
    let (items, agents) = waiting(&facts)?;
    let path = facts.get("executablePath")?;
    let place = if path.is_null() {
        String::new()
    } else {
        format!(" The copy EO resolved is `{}`.", t(&path))
    };
    let body = format!(
        "{label} is not signed in on this device, so EO is dispatching nothing to the agents that run on it. {items} waiting{agents}.{place} Sign it in and they carry on by themselves; nobody needs to reply on them. If you signed it in somewhere else, Try again asks {label} once more."
    );
    let opens = json!({ "type": "runtimeSignIn", "runtime": facts.get("runtime")?.to_value() });
    Ok(json!({
        "body": body,
        "options": [{ "kind": "open", "label": "Sign in", "opens": opens }, TRY_AGAIN_OPTION],
    }))
}

/// Port of `runtimeLimitHoldPrefix` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:230`).
pub fn runtime_limit_hold_prefix(runtime: Value) -> Result<String, String> {
    limit_prefix(&Js::of(&runtime))
}

fn limit_prefix(runtime: &Js<'_>) -> Result<String, String> {
    Ok(format!(
        "Waiting for {}'s usage limit to reset on this device.",
        label(runtime)?
    ))
}

/// `quota.resetsAt` as the quota port takes it: a non-number is never finite, so it reads as
/// one that is not.
fn resets_at(quota: &Js<'_>) -> Result<Option<f64>, String> {
    Ok(match quota.get("resetsAt")?.kind() {
        Kind::Undefined => None,
        Kind::Number(n) => Some(n),
        _ => Some(f64::NAN),
    })
}

/// `quotaWindowPhrase(quota.window)`: `window.trim()` throws on anything but a string.
fn window_phrase(quota: &Js<'_>) -> Result<String, String> {
    let window = quota.get("window")?;
    match window.as_string() {
        Some(w) if matches!(window.kind(), Kind::String(_)) => quota::quota_window_phrase(w),
        _ => window
            .get("trim")
            .and_then(|_| Err::<String, String>("TypeError: window.trim is not a function".into())),
    }
}

/// `quotaResetAt(quota.resetsAt, now)`.
fn reset_at(quota: &Js<'_>, now: f64) -> Result<Option<f64>, String> {
    let at = quota::quota_reset_at(resets_at(quota)?, now)?;
    Ok(Js::of(&at)
        .json()
        .filter(|v| !v.is_null())
        .map(|_| Js::of(&at).to_number()))
}

/// Port of `liftsWhen` (`runtimeBlocks.ts:274`).
fn lifts_when(quota: &Js<'_>, now: f64) -> Result<&'static str, String> {
    Ok(match reset_at(quota, now)? {
        None => {
            "This carries on by itself once a person says the window is back (Carry on now, on EO's message about the limit)"
        }
        Some(at) if at <= now => "This carries on by itself",
        Some(_) => "This carries on by itself then",
    })
}

/// Port of `runtimeLimitHoldNote` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:239`).
pub fn runtime_limit_hold_note(runtime: Value, quota: Value, now: f64) -> Result<String, String> {
    let (runtime, quota) = (Js::of(&runtime), Js::of(&quota));
    let label = label(&runtime)?;
    Ok(format!(
        "{} {label} refused a run: {} is full, so EO is dispatching nothing to the agents that run on it. {} {} — nobody needs to reply here.",
        limit_prefix(&runtime)?,
        window_phrase(&quota)?,
        quota::describe_quota_reset(resets_at(&quota)?, now)?,
        lifts_when(&quota, now)?
    ))
}

/// Port of `runtimeLimitStopNote` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:248`).
pub fn runtime_limit_stop_note(runtime: Value, reason: String) -> Result<String, String> {
    Ok(format!("{}\n\n{reason}", limit_prefix(&Js::of(&runtime))?))
}

/// Port of `runtimeLimitMessage` (`apps/desktop/src/main/supervisor/runtimeBlocks.ts:253`).
pub fn runtime_limit_message(facts: Value) -> Result<Value, String> {
    let facts = Js::of(&facts);
    let label = label(&facts.get("runtime")?)?;
    let (items, agents) = waiting(&facts)?;
    let quota = facts.get("quota")?;
    let now = facts.get("now")?.to_number();
    let known = reset_at(&quota, now)?.is_some();
    let tail = if known {
        format!(
            "They carry on by themselves when the window refreshes; nobody needs to reply on them. Carry on now tries {label} again before then."
        )
    } else {
        "EO cannot tell when the window refreshes, so they wait until you press Carry on now — dismissing this message leaves them waiting until EO is next started. Nobody needs to reply on them.".into()
    };
    let body = format!(
        "{label} has hit its plan limit on this device: {} is full, so EO is dispatching nothing to the agents that run on it. {} {items} waiting{agents}. {tail}",
        window_phrase(&quota)?,
        quota::describe_quota_reset(resets_at(&quota)?, now)?
    );
    Ok(json!({ "body": body, "options": [CARRY_ON_NOW_OPTION] }))
}

// ---------------------------------------------------------------------------------------------
// stepAttribution.ts

/// Port of `humanCommentsSince` (`apps/desktop/src/main/supervisor/stepAttribution.ts:163`).
pub fn human_comments_since(comments: Value, prior_run: Value) -> Result<Value, String> {
    let prior_run = Js::of(&prior_run);
    // `priorRun?.endedAt ?? null`
    let ended_at = if prior_run.is_nullish() {
        Js::owned(Value::Null)
    } else {
        prior_run.get("endedAt")?
    };
    let ended_at = if ended_at.is_undefined() {
        Js::owned(Value::Null)
    } else {
        ended_at
    };
    let comments = Js::of(&comments);
    let kept = comments.filter("comments", |comment| {
        if !comment.get("authorType")?.is_str("human") {
            return Ok(false);
        }
        if ended_at.is_null() || prior_run.is_undefined() {
            return Ok(true);
        }
        let created_at = comment.get("createdAt")?;
        Ok(gt(&created_at, &ended_at)
            || (created_at.strict_eq(&ended_at) && gt(&comment.get("id")?, &prior_run.get("id")?)))
    })?;
    Ok(Value::Array(kept.into_iter().cloned().collect()))
}

/// Port of `lastRunOf` (`apps/desktop/src/main/supervisor/stepAttribution.ts:190`).
pub fn last_run_of(runs: Value, agent_id: Value) -> Result<Value, String> {
    let agent_id = Js::of(&agent_id);
    let runs = Js::of(&runs);
    let mut finished = runs.filter("runs", |run| {
        Ok(run.get("agentId")?.strict_eq(&agent_id)
            && !run.get("endedAt")?.is_null()
            && !run.get("threadLost")?.truthy()
            && !run.get("threadId")?.is_null())
    })?;
    let ended = |run: &Value| -> Result<f64, String> {
        let run = Js::of(run);
        let at = run.get("endedAt")?;
        Ok(if at.is_nullish() { 0.0 } else { at.to_number() })
    };
    sort(&mut finished, |a, b| {
        let by_end = ended(a)? - ended(b)?;
        if by_end != 0.0 && !by_end.is_nan() {
            return Ok(by_end);
        }
        let below = lt(&Js::of(a).get("id")?, &Js::of(b).get("id")?);
        Ok(if below { -1.0 } else { 1.0 })
    })?;
    Ok(finished
        .last()
        .map_or_else(undefined_value, |run| (*run).clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempt_limit_stops_are_recognised() {
        let stop = attempt_limit_stop(3.0, "implement".into(), 3.0).unwrap();
        assert!(is_attempt_limit_stop(stop).unwrap());
        assert!(is_attempt_limit_stop(
            "Stopped after 1 attempt(s) in this \"a\" initiation (limit: 2) \" initiation (limit: 2).".into()
        )
        .unwrap());
        assert!(
            !is_attempt_limit_stop(
                "Stopped after 1 attempt(s) in this \"a\nb\" initiation (limit: 2).".into()
            )
            .unwrap()
        );
        assert!(!is_attempt_limit_stop("Stopped after x attempt(s)".into()).unwrap());
    }

    #[test]
    fn clocks_read_as_en_us_utc() {
        let at = Js::owned(json!(1_792_486_800_000_i64));
        assert_eq!(locale_string(&at), "10/20/2026, 9:00:00 AM");
        assert_eq!(locale_time(&Js::owned(json!(43_200_000))), "12:00:00 PM");
        assert_eq!(locale_time(&Js::UNDEFINED), "Invalid Date");
        assert_eq!(
            locale_string(&Js::owned(json!(-8.64e15))),
            "4/20/271822, 12:00:00 AM"
        );
        assert_eq!(
            locale_string(&Js::owned(json!(-62_198_755_200_000_i64))),
            "1/1/2, 12:00:00 AM"
        );
        assert_eq!(locale_time(&Js::owned(Value::Null)), "12:00:00 AM");
    }

    #[test]
    fn blockers_in_words() {
        let words = blocker_words(
            json!({ "kind": "mention_depth", "agents": ["A", "B", "C"], "hops": 4, "cap": 3 }),
        )
        .unwrap()
        .0;
        assert!(
            words["condition"]
                .as_str()
                .unwrap()
                .starts_with("A, B and C have mentioned")
        );
        let gate = json!({ "kind": "open_dependency", "wait": "reached", "dependencyKey": "EO-1", "gateStepName": null, "nowAt": "Review" });
        assert_eq!(
            blocker_words(gate).unwrap().0["condition"],
            json!("it waits for EO-1 to reach a step its pipeline no longer has (now at Review)")
        );
        assert_eq!(
            blocker_words(json!({ "kind": "nope" })).unwrap().0,
            undefined_value()
        );
        assert!(resume_outlook("S".into(), json!({ "kind": "nope" })).is_err());
        assert!(resume_outlook("S".into(), undefined_value()).is_err());
        assert_eq!(
            resume_outlook("S".into(), Value::Null).unwrap(),
            "It can be picked up again from the same step."
        );
        let refusal =
            rerun_refusal(json!({ "name": "Review" }), json!({ "kind": "run_active" })).unwrap();
        assert!(
            refusal
                .starts_with("EO did not run \"Review\" again as you asked: an agent is working")
        );
        assert!(
            rerun_refusal(json!({ "name": "R" }), json!({ "kind": "held" }))
                .unwrap()
                .contains("Resume it. Then ask again.")
        );
        assert!(names_in_words(&Js::owned(json!("ab"))).is_err());
        assert_eq!(names_in_words(&Js::owned(json!("a"))).unwrap(), "a");
        assert_eq!(
            gate_refusal_line(json!({ "kind": "x" })).unwrap(),
            undefined_value()
        );
    }

    #[test]
    fn unrecorded_blockers_in_words() {
        let condition = |b: Value| blocker_words(b).unwrap().0["condition"].clone();
        let at = 1_792_486_800_000_i64;
        assert_eq!(
            condition(
                json!({ "kind": "agent_unavailable", "why": "other_project", "agentName": null })
            ),
            json!(
                "the agent it names, the agent this step names, works for another project than this ticket's"
            )
        );
        assert_eq!(
            condition(json!({ "kind": "watching", "nextCheckAt": at, "giveUpAt": at })),
            json!(
                "this step keeps checking on something outside EO; its next check would be at 10/20/2026, 9:00:00 AM, but it gives up first, at 10/20/2026, 9:00:00 AM, and will not check again before then"
            )
        );
        assert_eq!(
            condition(json!({ "kind": "watch_held", "reason": "woke", "until": at + 46_805_000 })),
            json!(
                "this step keeps checking on something outside EO, and the computer has just woken, so it waits until 10:00:05 PM for the network to come back before it checks"
            )
        );
        assert_eq!(
            condition(
                json!({ "kind": "route_limit", "fromStepName": "Review", "label": "changes", "count": 3, "since": 5, "limit": 3 })
            ),
            json!(
                "it came here by \"Review\" → changes, which has been taken 3 times since anybody last commented on it, and that route's limit is 3"
            )
        );
        assert_eq!(
            condition(
                json!({ "kind": "touches_overlap", "holderKey": "EO-2", "path": "a/b", "holderPath": "a" })
            ),
            json!(
                "EO-2 is already under way and changes a, which overlaps a/b here, so this waits rather than collide with it"
            )
        );
        assert_eq!(
            blocker_words(json!({ "kind": "agent_unavailable", "why": "other" }))
                .unwrap()
                .0,
            undefined_value()
        );
    }

    #[test]
    fn runtime_messages() {
        assert_eq!(runtime_label(json!("codex")).unwrap(), json!("Codex"));
        assert_eq!(runtime_label(json!("toString")).unwrap(), undefined_value());
        assert!(runtime_label(json!("fake")).is_err());
        assert_eq!(runtime_of(json!({ "provider": "fake" })).unwrap(), None);
        assert!(is_sign_in_stop(json!("Stopped for a sign-in: x")).unwrap());
        assert!(!is_sign_in_stop(json!(3)).unwrap());
        let facts = json!({ "runtime": "claude", "executablePath": null, "itemCount": 2, "agentNames": ["A", "B"] });
        let message = runtime_sign_in_message(facts).unwrap();
        assert!(
            message["body"]
                .as_str()
                .unwrap()
                .contains("2 items are waiting for A and B.")
        );
        let facts = json!({ "runtime": "claude", "itemCount": 1, "agentNames": [], "now": 0, "quota": { "window": "five_hour" } });
        let message = runtime_limit_message(facts).unwrap();
        assert!(
            message["body"]
                .as_str()
                .unwrap()
                .contains("its five-hour usage window is full")
        );
        assert!(
            told_of_runtime_hold(runtime_hold_note(json!("claude")).unwrap(), json!("claude"))
                .unwrap()
        );
    }

    #[test]
    fn watermarks() {
        let run = |id: &str, ended: Value| json!({ "id": id, "agentId": "a", "endedAt": ended, "threadLost": false, "threadId": "t" });
        let runs = json!([
            run("2", json!(5)),
            run("1", json!(5)),
            run("0", json!(9)),
            run("9", Value::Null)
        ]);
        assert_eq!(last_run_of(runs, json!("a")).unwrap()["id"], json!("0"));
        assert_eq!(
            last_run_of(json!([]), json!("a")).unwrap(),
            undefined_value()
        );
        let comments = json!([
            { "id": "c1", "authorType": "human", "createdAt": 5 },
            { "id": "3", "authorType": "human", "createdAt": 5 },
            { "id": "c3", "authorType": "agent", "createdAt": 9 },
        ]);
        let since =
            human_comments_since(comments.clone(), json!({ "id": "2", "endedAt": 5 })).unwrap();
        assert_eq!(since.as_array().unwrap().len(), 2);
        let all = human_comments_since(comments, undefined_value()).unwrap();
        assert_eq!(all.as_array().unwrap().len(), 2);
    }
}
