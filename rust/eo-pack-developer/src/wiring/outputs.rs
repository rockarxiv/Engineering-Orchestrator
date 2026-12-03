//! The answers the pack's wiring reads a run's result as, held as zod holds them and given back as
//! zod's `parse` gives them (a `z.object` keeps its own keys, in its own order, and drops the
//! rest): `ReviewOutputSchema` (`packages/core/src/schemas/review.ts`), `ReviewPlanOutputSchema`
//! and `PlanCommentResponseOutputSchema` (`schemas/commentPlan.ts`), and `IntakeAnswerSchema`
//! (`schemas/intake.ts`), as far as the wiring reads it. None where the answer fails its schema,
//! where the TypeScript's `safeParse` fails.

use serde_json::{Map, Value};

/// `z.string()`.
fn string(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

/// `z.string().min(1)`: JavaScript's length, which is zero only for the empty string.
fn non_empty(value: Option<&Value>) -> Option<&str> {
    string(value).filter(|text| !text.is_empty())
}

/// `.optional()` on a schema: absent (or `undefined`, which JSON does not carry) passes; any
/// other value is held to `check`.
fn optional(value: Option<&Value>, check: impl FnOnce(&Value) -> bool) -> Option<Option<Value>> {
    match value {
        None => Some(None),
        Some(present) => check(present).then(|| Some(present.clone())),
    }
}

/// `MemoryUsedSchema`: `z.array(z.string()).optional()`.
fn memory_used(value: Option<&Value>) -> Option<Option<Value>> {
    optional(value, |present| {
        present
            .as_array()
            .is_some_and(|ids| ids.iter().all(Value::is_string))
    })
}

/// `z.array(z.string().min(1)).min(1)`.
fn blocking_issues(value: Option<&Value>) -> Option<Value> {
    let issues = value?.as_array()?;
    (!issues.is_empty() && issues.iter().all(|issue| non_empty(Some(issue)).is_some()))
        .then(|| Value::Array(issues.clone()))
}

/// The object a `z.object` parses into: its keys in its order, `undefined` ones left out.
struct Parsed(Map<String, Value>);

impl Parsed {
    fn new() -> Self {
        Self(Map::new())
    }

    fn with(mut self, key: &str, value: Value) -> Self {
        self.0.insert(key.to_owned(), value);
        self
    }

    fn with_optional(mut self, key: &str, value: Option<Value>) -> Self {
        if let Some(value) = value {
            self.0.insert(key.to_owned(), value);
        }
        self
    }

    fn done(self) -> Value {
        Value::Object(self.0)
    }
}

/// `CriterionResultSchema`: `{ criterion: min(1), result: met|not_met|not_assessed, note?: string }`.
fn criterion_result(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    let criterion = non_empty(fields.get("criterion"))?;
    let result = string(fields.get("result"))
        .filter(|result| matches!(*result, "met" | "not_met" | "not_assessed"))?;
    let note = optional(fields.get("note"), Value::is_string)?;
    Some(
        Parsed::new()
            .with("criterion", Value::from(criterion))
            .with("result", Value::from(result))
            .with_optional("note", note)
            .done(),
    )
}

/// `ReviewOutputSchema.safeParse(value)`: the review as parsed, or none.
pub fn review(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    let verdict = string(fields.get("verdict"))?;
    let feedback = string(fields.get("feedback"))?;
    let parsed = Parsed::new()
        .with("verdict", Value::from(verdict))
        .with("feedback", Value::from(feedback));
    let parsed = match verdict {
        "approve" => parsed.with_optional(
            "pull_request_body",
            optional(fields.get("pull_request_body"), Value::is_string)?,
        ),
        "reject" => {
            let coverage = fields
                .get("criteria_coverage")?
                .as_array()?
                .iter()
                .map(criterion_result)
                .collect::<Option<Vec<_>>>()?;
            parsed
                .with("criteria_coverage", Value::Array(coverage))
                .with(
                    "blocking_issues",
                    blocking_issues(fields.get("blocking_issues"))?,
                )
        }
        "needs_user_input" => parsed,
        _ => return None,
    };
    Some(
        parsed
            .with_optional("memoryUsed", memory_used(fields.get("memoryUsed"))?)
            .done(),
    )
}

/// `ReviewPlanOutputSchema.safeParse(value)`: the plan's review as parsed, or none.
pub fn review_plan(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    let verdict = string(fields.get("verdict"))?;
    let feedback = string(fields.get("feedback"))?;
    let parsed = Parsed::new()
        .with("verdict", Value::from(verdict))
        .with("feedback", Value::from(feedback));
    let parsed = match verdict {
        "approve" | "needs_user_input" => parsed,
        "reject" => parsed.with(
            "blocking_issues",
            blocking_issues(fields.get("blocking_issues"))?,
        ),
        _ => return None,
    };
    Some(
        parsed
            .with_optional("memoryUsed", memory_used(fields.get("memoryUsed"))?)
            .done(),
    )
}

/// `PlannedCommentSchema`: `{ comment_id: min(1), change: min(1) | null, reply: min(1) }`.
fn planned_comment(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    let comment_id = non_empty(fields.get("comment_id"))?;
    let change = match fields.get("change")? {
        Value::Null => Value::Null,
        change => Value::from(non_empty(Some(change))?),
    };
    let reply = non_empty(fields.get("reply"))?;
    Some(
        Parsed::new()
            .with("comment_id", Value::from(comment_id))
            .with("change", change)
            .with("reply", Value::from(reply))
            .done(),
    )
}

/// `PlanCommentResponseOutputSchema.safeParse(value)`: the plan as parsed, or none.
pub fn plan_comment_response(value: &Value) -> Option<Value> {
    let fields = value.as_object()?;
    let summary = non_empty(fields.get("summary"))?;
    let comments = fields
        .get("comments")?
        .as_array()?
        .iter()
        .map(planned_comment)
        .collect::<Option<Vec<_>>>()?;
    Some(
        Parsed::new()
            .with("summary", Value::from(summary))
            .with("comments", Value::Array(comments))
            .with_optional("memoryUsed", memory_used(fields.get("memoryUsed"))?)
            .done(),
    )
}

/// `IntakeAnswerSchema.safeParse(value)`'s `type`: a `looseObject` with a non-empty `type` and
/// `ready: true`.
pub fn intake_type(value: &Value) -> Option<&str> {
    let fields = value.as_object()?;
    if fields.get("ready") != Some(&Value::Bool(true)) {
        return None;
    }
    non_empty(fields.get("type"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_review_parses_as_zod_parses_it() {
        assert_eq!(
            review(&json!({ "verdict": "approve", "feedback": "ok", "extra": 1 })),
            Some(json!({ "verdict": "approve", "feedback": "ok" }))
        );
        assert_eq!(
            review(&json!({ "verdict": "approve", "feedback": "ok", "pull_request_body": null })),
            None
        );
        assert_eq!(
            review(&json!({
                "memoryUsed": ["m"],
                "verdict": "reject",
                "feedback": "no",
                "blocking_issues": ["a"],
                "criteria_coverage": [{ "result": "met", "criterion": "c", "x": 1 }]
            })),
            Some(json!({
                "verdict": "reject",
                "feedback": "no",
                "criteria_coverage": [{ "criterion": "c", "result": "met" }],
                "blocking_issues": ["a"],
                "memoryUsed": ["m"]
            }))
        );
        assert_eq!(
            review(
                &json!({ "verdict": "reject", "feedback": "no", "blocking_issues": [], "criteria_coverage": [] })
            ),
            None
        );
        assert_eq!(review(&json!({ "verdict": "maybe", "feedback": "" })), None);
    }

    #[test]
    fn a_plan_and_its_review_parse_as_zod_parses_them() {
        assert_eq!(
            plan_comment_response(&json!({
                "summary": "s",
                "comments": [{ "comment_id": "1", "change": null, "reply": "r" }]
            })),
            Some(json!({
                "summary": "s",
                "comments": [{ "comment_id": "1", "change": null, "reply": "r" }]
            }))
        );
        assert_eq!(
            plan_comment_response(&json!({
                "summary": "s",
                "comments": [{ "comment_id": "1", "reply": "r" }]
            })),
            None
        );
        assert_eq!(
            review_plan(&json!({ "verdict": "reject", "feedback": "f", "blocking_issues": ["x"] })),
            Some(json!({ "verdict": "reject", "feedback": "f", "blocking_issues": ["x"] }))
        );
        assert_eq!(
            intake_type(&json!({ "type": "story", "ready": true })),
            Some("story")
        );
        assert_eq!(
            intake_type(&json!({ "type": "story", "ready": false })),
            None
        );
    }
}
