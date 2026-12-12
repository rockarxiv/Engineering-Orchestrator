//! `supervisor/routeLimits.ts`: route traversal limits, the host's half (EO-921, ARCHITECTURE.md,
//! "Guardrails").
//!
//! A route may say how many times it may be taken since a person last commented. The count is
//! derived, never stored (invariant 6): the item's moves on the route after its newest comment
//! from a person. The move past the limit still happens; the item is then held on the step it
//! arrived at (`route_limit`, in the engine's scheduler) until a person says something, and the
//! comment that holds it says why (invariant 8). The graphs, arrivals and traversals are asked
//! through [`Unported`](crate::core::unported::Unported).

use serde_json::{Value, json};

use super::asked::{field, found, object, same};
use crate::core::memory::js::{get, iso_string, items};
use crate::core::store::Outcome;
use crate::core::unported::Deps;

/// The marker the hold's comment carries, so one hold is said once.
pub const ROUTE_LIMIT_COMMENT_PREFIX: &str = "Held before ";

/// One cached graph: `{ steps, routes }` by `pipelineId` and version.
struct Graphs<'d> {
    deps: Deps<'d>,
    held: Vec<(String, Value)>,
}

impl Graphs<'_> {
    fn of(&mut self, pipeline_id: &Value, version_id: &Value) -> Outcome<Value> {
        let key = format!(
            "{}\u{0}{}",
            eo_js::Js::of(pipeline_id).to_js_string(),
            if version_id.is_null() || crate::core::unported::is_undefined(version_id) {
                String::new()
            } else {
                eo_js::Js::of(version_id).to_js_string()
            }
        );
        if let Some((_, graph)) = self.held.iter().find(|(held, _)| *held == key) {
            return Ok(graph.clone());
        }
        let graph = self.deps.ask(
            "graphForItem",
            vec![object([
                ("pipelineId", pipeline_id.clone()),
                ("pipelineVersionId", version_id.clone()),
            ])],
        )?;
        self.held.push((key, graph.clone()));
        Ok(graph)
    }
}

/// `routeOverruns(db, items)`: every one of `items` held by a route's traversal limit, by item
/// id, in the order the arrivals were read — each `{ hold, route, fromStep, traversals }`.
pub fn route_overruns(deps: Deps<'_>, candidates: &[Value]) -> Outcome<Vec<(Value, Value)>> {
    let mut held: Vec<(Value, Value)> = Vec::new();
    let mut graphs = Graphs {
        deps,
        held: Vec::new(),
    };
    let arrivals = deps.ask("latestResultArrivals", Vec::new())?;
    for arrival in items(Some(&arrivals)) {
        let item_id = field(arrival, "itemId");
        let Some(item) = candidates
            .iter()
            .rev()
            .find(|item| same(&field(item, "id"), &item_id))
        else {
            continue;
        };
        let pipeline_id = field(item, "pipelineId");
        if pipeline_id.is_null() {
            continue;
        }
        let from_step_id = field(arrival, "fromStepId");
        let mut graph = graphs.of(&pipeline_id, &field(item, "pipelineVersionId"))?;
        if !items(get(&graph, "steps"))
            .iter()
            .any(|step| same(&field(step, "id"), &from_step_id))
        {
            let left_version = field(arrival, "fromPipelineVersionId");
            let left = if left_version.is_null() {
                None
            } else {
                found(deps.ask("getPipelineVersion", vec![left_version.clone()])?)
            };
            let source = match left.as_ref().and_then(|left| get(left, "pipelineId")) {
                Some(source) if !source.is_null() => Some(source.clone()),
                _ => found(deps.ask("getStep", vec![from_step_id.clone()])?)
                    .map(|step| field(&step, "pipelineId"))
                    .filter(|source| !crate::core::unported::is_undefined(source)),
            };
            let Some(source) = source else {
                continue;
            };
            if same(&source, &pipeline_id) {
                continue;
            }
            graph = graphs.of(&source, &left_version)?;
        }
        if let Some(overrun) = overrun_of(deps, item, arrival, &graph)? {
            let id = field(item, "id");
            match held.iter_mut().find(|(key, _)| same(key, &id)) {
                Some(entry) => entry.1 = overrun,
                None => held.push((id, overrun)),
            }
        }
    }
    Ok(held)
}

/// `routeOverrunFor(db, item)`: whether this item stands where a route past its limit left it.
pub fn route_overrun_for(deps: Deps<'_>, item: &Value) -> Outcome<Option<Value>> {
    let held = route_overruns(deps, std::slice::from_ref(item))?;
    let id = field(item, "id");
    Ok(held
        .into_iter()
        .find(|(key, _)| same(key, &id))
        .map(|(_, overrun)| overrun))
}

fn overrun_of(
    deps: Deps<'_>,
    item: &Value,
    arrival: &Value,
    graph: &Value,
) -> Outcome<Option<Value>> {
    let Some(route) = items(get(graph, "routes")).iter().find(|candidate| {
        same(
            &field(candidate, "fromStepId"),
            &field(arrival, "fromStepId"),
        ) && same(&field(candidate, "resultKey"), &field(arrival, "resultKey"))
    }) else {
        return Ok(None);
    };
    let limit = field(route, "traversalLimit");
    if limit.is_null() {
        return Ok(None);
    }
    let since = deps.ask("lastHumanCommentAt", vec![field(item, "id")])?;
    let traversals = deps.ask(
        "listRouteTraversals",
        vec![
            field(item, "id"),
            field(route, "fromStepId"),
            field(route, "resultKey"),
            since.clone(),
        ],
    )?;
    let count = items(Some(&traversals)).len();
    #[expect(clippy::cast_precision_loss, reason = "a count of moves")]
    let counted = count as f64;
    if counted <= eo_js::Js::of(&limit).to_number() {
        return Ok(None);
    }
    let from_step = items(get(graph, "steps"))
        .iter()
        .find(|step| same(&field(step, "id"), &field(route, "fromStepId")))
        .cloned();
    let from_step_name = match from_step.as_ref().and_then(|step| get(step, "name")) {
        Some(name) if !name.is_null() => name.clone(),
        _ => field(route, "fromStepId"),
    };
    Ok(Some(json!({
        "hold": object([
            ("fromStepId", field(route, "fromStepId")),
            ("fromStepName", from_step_name),
            ("resultKey", field(route, "resultKey")),
            ("label", field(route, "label")),
            ("count", json!(count)),
            ("limit", limit),
            ("since", since),
        ]),
        "route": route,
        "fromStep": from_step.unwrap_or(Value::Null),
        "traversals": traversals,
    })))
}

/// `new Date(ms).toLocaleString()` as EO's main process writes it (`en-US`, UTC):
/// "6/15/2025, 3:06:40 PM".
pub fn locale_string(ms: f64) -> String {
    if !ms.is_finite() {
        return "Invalid Date".into();
    }
    let iso = iso_string(ms);
    let part =
        |from: usize, to: usize| iso.get(from..to).unwrap_or("0").parse::<u32>().unwrap_or(0);
    let (year, month, day) = (part(0, 4), part(5, 7), part(8, 10));
    let (hour, minute, second) = (part(11, 13), part(14, 16), part(17, 19));
    let half = if hour < 12 { "AM" } else { "PM" };
    let twelve = match hour % 12 {
        0 => 12,
        other => other,
    };
    format!("{month}/{day}/{year}, {twelve}:{minute:02}:{second:02} {half}")
}

/// The core's half of `routeLimit.notes` (rust/W8.md R3, `routeLimitNoteLines`): of each installed
/// pack's paragraph as it said it — a string, nothing, or `{ failed }` with what it threw — the
/// lines that say something go into the hold's comment, and each failure is a warning. A pack's
/// paragraph is extra, so the core's comment holds without it. The paragraphs themselves are the
/// packs' (`Pack::route_limit_notes`, `routeLimitNotes.ts`).
pub fn route_limit_note_lines(answers: &Value) -> (Vec<String>, Vec<String>) {
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    for answer in answers.as_array().map(Vec::as_slice).unwrap_or_default() {
        match answer {
            Value::String(line) => {
                if !crate::ported::js_trim(line).is_empty() {
                    lines.push(line.clone());
                }
            }
            Value::Object(fields) if fields.contains_key("failed") => warnings.push(format!(
                "[eo] a pack's note on a route limit failed: {}",
                eo_js::Js::of(&fields["failed"]).to_js_string()
            )),
            _ => {}
        }
    }
    (lines, warnings)
}

/// `routeLimitComment(step, overrun, packLines)`: the comment that holds the item — which route,
/// how many times and since when, the limit, and that a reply lets it carry on.
pub fn route_limit_comment(step: &Value, overrun: &Value, pack_lines: &[String]) -> String {
    let hold = &overrun["hold"];
    let name = |value: &Value, key: &str| eo_js::Js::of(&field(value, key)).to_js_string();
    let since = match get(hold, "since") {
        Some(Value::Null) => "since this ticket was filed".to_owned(),
        other => format!(
            "since a person last commented, at {}",
            locale_string(other.map_or(f64::NAN, |at| eo_js::Js::of(at).to_number()))
        ),
    };
    let from = name(hold, "fromStepName");
    let taken = format!(
        "the route \"{from}\" → {} has been taken {} times {since}, and its limit is {}.",
        name(hold, "label"),
        name(hold, "count"),
        name(hold, "limit")
    );
    let said = format!(
        "The move it just made has happened, so what \"{from}\" said is above where it always is"
    );
    let step_name = name(step, "name");
    let runs = get(step, "runs").is_some_and(|runs| eo_js::Js::of(runs).truthy());
    let mut paragraphs = vec![if runs {
        format!(
            "Held before \"{step_name}\" runs: {taken} {said}; nothing runs here until somebody answers."
        )
    } else {
        format!(
            "Held before it goes on from \"{step_name}\": {taken} {said}, and nothing runs on \"{step_name}\" by itself."
        )
    }];
    paragraphs.extend(pack_lines.iter().cloned());
    paragraphs.push("Reply here and it carries on from your reply, with the count starting again. Narrowing what the ticket asks for, or saying it should go on as it is, both count — or move it yourself.".to_owned());
    paragraphs.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_reads_as_node_s_locale_string_in_utc() {
        assert_eq!(locale_string(1_750_000_000_000.0), "6/15/2025, 3:06:40 PM");
        assert_eq!(locale_string(0.0), "1/1/1970, 12:00:00 AM");
    }
}
