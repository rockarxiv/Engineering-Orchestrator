//! `briefProblems` (`packages/engine/src/stepBrief.ts`), native: what is wrong with the briefs a
//! pipeline's steps declare (EO-827). `isCommentKind` is `rust/core-stepbrief-rs`'s.

use crate::js::{JsResult, field, is, map_pairs, text};
use eo_js::Js;
use serde::Serialize;
use serde_json::Value;

// recorded-literal: the constant COMMENT_KINDS from @eo/core
const COMMENT_KINDS: [&str; 7] = [
    "note",
    "question",
    "decision",
    "approval",
    "rejection",
    "escalation",
    "output",
];

/// One refusal of a declared brief, on the step that declares it (`BriefProblem`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BriefProblem {
    pub step_id: Value,
    pub message: String,
}

fn is_comment_kind(kind: &Js<'_>) -> JsResult<bool> {
    match kind.as_string() {
        Some(kind) => core_stepbrief_rs::port::is_comment_kind(kind),
        None => Ok(false),
    }
}

/// Port of `briefProblems`. `steps` is an array; `item_types` a `Map` as JSON carries it.
pub fn brief_problems(steps: &Value, item_types: &Value) -> JsResult<Vec<BriefProblem>> {
    let steps_js = Js::of(steps);
    let steps = steps_js.array_for("map", "steps")?;
    let ids: Vec<Value> = steps
        .iter()
        .map(|step| field(step, "id"))
        .collect::<JsResult<_>>()?;
    let mut problems = Vec::new();
    for step in steps {
        let brief = Js::of(step).get("brief")?.to_value();
        let brief_js = Js::of(&brief);
        if brief_js.is_nullish()
            || eo_js::gt(&Js::owned(serde_json::json!(1)), &brief_js.get("length")?)
        {
            continue;
        }
        let step_id = field(step, "id")?;
        let on = format!("The brief on \"{}\"", text(step, "name")?);
        if !is(step, "type", "user")? {
            problems.push(BriefProblem {
                step_id,
                message: format!(
                    "{on} cannot be shown: only a step a person decides on has a decision to brief."
                ),
            });
            continue;
        }
        for part in brief_js.array_for("for", "step.brief")? {
            let part_js = Js::of(part);
            let show = part_js.get("show")?;
            if show.is_str("output") {
                let target = part_js.get("step")?;
                if !ids.iter().any(|id| Js::of(id).strict_eq(&target)) {
                    problems.push(BriefProblem {
                        step_id: step_id.clone(),
                        message: format!(
                            "{on} shows the output of \"{}\", a step this pipeline does not have.",
                            target.to_js_string()
                        ),
                    });
                }
            }
            if show.is_str("comment") {
                let kind = part_js.get("kind")?;
                let role = part_js.get("role")?;
                if kind.is_undefined() && role.is_undefined() {
                    problems.push(BriefProblem {
                        step_id: step_id.clone(),
                        message: format!(
                            "{on} shows a comment without saying which kind or whose."
                        ),
                    });
                } else if !kind.is_undefined() && !is_comment_kind(&kind)? {
                    problems.push(BriefProblem {
                        step_id: step_id.clone(),
                        message: format!(
                            "{on} shows the newest \"{}\" comment, which is not a kind of comment: use one of {}.",
                            kind.to_js_string(),
                            COMMENT_KINDS.join(", ")
                        ),
                    });
                }
            }
            if show.is_str("field") {
                let wanted = part_js.get("field")?.to_js_string();
                let mut declared = false;
                for (_, each) in map_pairs(item_types) {
                    let shape = Js::of(&each).get("specShape")?.to_value();
                    let properties = Js::of(&shape).get("properties")?.to_value();
                    if matches!(Js::of(&properties).kind(), eo_js::Kind::Object(o) if o.contains_key(&wanted))
                    {
                        declared = true;
                        break;
                    }
                }
                if !declared {
                    problems.push(BriefProblem {
                        step_id: step_id.clone(),
                        message: format!("{on} shows the field \"{wanted}\", which no item type on this project declares."),
                    });
                }
            }
        }
    }
    Ok(problems)
}
