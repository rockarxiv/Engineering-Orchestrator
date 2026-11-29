//! The Rust port of `packages/core/src/schemas/verification.ts`: what a column head says is
//! checked (EO-312), and who a human step waits on (EO-323).
//!
//! The schema stays in TypeScript; these are the functions the file exports. A faithful
//! translation: values are read with JS semantics (`eo_js`), in the original's order, so a
//! malformed step or row throws where the original throws.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::Value;

/// `entryFor`: the step's row, by id.
fn entry_for<'v>(verification: &'v Js<'_>, step_id: &Js<'_>) -> Result<Js<'v>, String> {
    let found = verification.find("verification", |candidate| {
        Ok(candidate.get("stepId")?.strict_eq(step_id))
    })?;
    Ok(Js::opt(found))
}

/// `entry?.[key]`.
fn optional<'v>(entry: &'v Js<'_>, key: &str) -> Result<Js<'v>, String> {
    if entry.is_nullish() {
        Ok(Js::UNDEFINED)
    } else {
        entry.get(key)
    }
}

/// Port of `saysWhatIsChecked` (`packages/core/src/schemas/verification.ts:138`).
pub fn says_what_is_checked(steps: Value, verification: Value) -> Result<bool, String> {
    let (steps, verification) = (Js::of(&steps), Js::of(&verification));
    if verification
        .get("length")?
        .strict_eq(&Js::owned(Value::from(0)))
    {
        return Ok(false);
    }
    steps.some("steps", |step| {
        if step.get("type")?.is_str("user") {
            return Ok(false);
        }
        let entry = entry_for(&verification, &step.get("id")?)?;
        Ok(!optional(&entry, "kindVerifies")?.strict_eq(&Js::owned(Value::Bool(true))))
    })
}

/// Port of `namesAnOwner` (`packages/core/src/schemas/verification.ts:170`).
pub fn names_an_owner(step: Value, verification: Value) -> Result<bool, String> {
    let (step, verification) = (Js::of(&step), Js::of(&verification));
    if !step.get("type")?.is_str("user") {
        return Ok(false);
    }
    let entry = entry_for(&verification, &step.get("id")?)?;
    Ok(!optional(&entry, "waitsOn")?.is_nullish())
}

/// Port of `verificationLine` (`packages/core/src/schemas/verification.ts:174`).
pub fn verification_line(step: Value, verification: Value) -> Result<String, String> {
    let (step, verification) = (Js::of(&step), Js::of(&verification));
    let entry = entry_for(&verification, &step.get("id")?)?;
    if step.get("type")?.is_str("user") {
        let waits_on = optional(&entry, "waitsOn")?;
        if waits_on.is_nullish() {
            return Ok("You approve here".into());
        }
        let how = if entry.get("waitsOnKind")?.is_str("group") {
            "anyone claims"
        } else {
            "approves here"
        };
        return Ok(format!("{} · {how}", waits_on.to_js_string()));
    }
    let checks = optional(&entry, "checks")?;
    let checks = if checks.is_nullish() {
        Js::owned(Value::Array(Vec::new()))
    } else {
        checks
    };
    if checks.get("length")?.strict_eq(&Js::owned(Value::from(0))) {
        return Ok("Not checked until Approve".into());
    }
    let words = checks
        .array_for("join", "checks")?
        .iter()
        .map(|c| {
            let c = Js::of(c);
            if c.is_nullish() {
                String::new()
            } else {
                c.to_js_string()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!("EO checks: {words}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(step: &str, checks: Value, kind_verifies: bool) -> Value {
        json!({ "stepId": step, "checks": checks, "verifiesAction": true, "kindVerifies": kind_verifies, "waitsOn": null })
    }

    #[test]
    fn boards_speak_only_where_something_cannot_be_vouched_for() {
        let steps = json!([{ "id": "a", "type": "agent" }, { "id": "u", "type": "user" }]);
        assert!(!says_what_is_checked(steps.clone(), json!([])).unwrap());
        assert!(!says_what_is_checked(steps.clone(), json!([row("a", json!([]), true)])).unwrap());
        assert!(says_what_is_checked(steps, json!([row("a", json!([]), false)])).unwrap());
        assert!(says_what_is_checked(json!({}), json!([1])).is_err());
    }

    #[test]
    fn lines_for_heads() {
        let agent = json!({ "id": "a", "type": "agent" });
        assert_eq!(
            verification_line(
                agent.clone(),
                json!([row("a", json!(["commits", "tests ran"]), true)])
            )
            .unwrap(),
            "EO checks: commits, tests ran"
        );
        assert_eq!(
            verification_line(agent, json!([])).unwrap(),
            "Not checked until Approve"
        );
        let user = json!({ "id": "u", "type": "user" });
        let group = json!([{ "stepId": "u", "waitsOn": "Support", "waitsOnKind": "group" }]);
        assert_eq!(
            verification_line(user.clone(), group.clone()).unwrap(),
            "Support · anyone claims"
        );
        assert!(names_an_owner(user.clone(), group).unwrap());
        assert_eq!(
            verification_line(user, json!([])).unwrap(),
            "You approve here"
        );
        assert!(verification_line(Value::Null, json!([])).is_err());
    }
}
