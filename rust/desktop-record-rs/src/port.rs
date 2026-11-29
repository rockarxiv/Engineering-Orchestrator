//! The Rust port of `apps/desktop/src/main/record/runCommand.ts`: a run, as it travels
//! (EO-324), and the patch a run command makes to a row wherever it lands.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it. The rest of the directory does I/O
//! and stays in TypeScript.

#![forbid(unsafe_code)]

use eo_js::{Js, number_value};
use serde_json::{Map, Value};

/// The fields `asRunCommand` copies from the run as they are, after `kind`, `id` and `runId`,
/// in its order. `true` marks the three it copies with `?? null`.
const RUN_FIELDS: [(&str, bool); 22] = [
    ("itemId", false),
    ("agentId", false),
    ("stepId", false),
    ("action", false),
    ("status", false),
    ("startedAt", false),
    ("endedAt", false),
    ("error", false),
    ("result", true),
    ("checks", true),
    ("verification", true),
    ("tokensIn", false),
    ("tokensOut", false),
    ("cacheReadTokens", false),
    ("cacheWriteTokens", false),
    ("turns", false),
    ("turnsScope", false),
    ("costCents", false),
    ("attempt", false),
    ("initiationId", false),
    ("interruption", false),
    ("dryRun", false),
];

/// The fields `runPatchFrom` writes after `startedAt`, in its order.
const PATCH_FIELDS: [&str; 14] = [
    "endedAt",
    "error",
    "result",
    "checks",
    "verification",
    "tokensIn",
    "tokensOut",
    "cacheReadTokens",
    "cacheWriteTokens",
    "turns",
    "turnsScope",
    "costCents",
    "interruption",
    "updatedAt",
];

/// `value ?? null`.
fn or_null(value: &Js<'_>) -> Value {
    if value.is_nullish() {
        Value::Null
    } else {
        value.to_value()
    }
}

/// Port of `asRunCommand` (`apps/desktop/src/main/record/runCommand.ts:30`).
pub fn as_run_command(run: Value, id: String, updated_at: f64) -> Result<Value, String> {
    let run = Js::of(&run);
    let mut out = Map::new();
    out.insert("kind".into(), Value::from("run"));
    out.insert("id".into(), Value::from(id));
    out.insert("runId".into(), run.get("id")?.to_value());
    for (field, nullish) in RUN_FIELDS {
        let value = run.get(field)?;
        let value = if nullish {
            or_null(&value)
        } else {
            value.to_value()
        };
        out.insert(field.into(), value);
    }
    out.insert("updatedAt".into(), number_value(updated_at));
    Ok(Value::Object(out))
}

/// Port of `runPatchFrom` (`apps/desktop/src/main/record/runCommand.ts:73`).
pub fn run_patch_from(command: Value) -> Result<Value, String> {
    let command = Js::of(&command);
    let mut out = Map::new();
    out.insert("status".into(), command.get("status")?.to_value());
    // `startedAt` only when the sender had one: `null` leaves the column as it was.
    let started_at = command.get("startedAt")?;
    if !started_at.is_null() {
        out.insert("startedAt".into(), started_at.to_value());
    }
    for field in PATCH_FIELDS {
        out.insert(field.into(), command.get(field)?.to_value());
    }
    Ok(Value::Object(out))
}

/// Port of `runCommandId` (`apps/desktop/src/main/record/runCommand.ts:118`).
pub fn run_command_id(run_id: Value, status: String) -> Result<String, String> {
    Ok(format!("{}:row:{status}", Js::of(&run_id).to_js_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_run_travels_and_lands() {
        let command = as_run_command(
            json!({ "id": "r", "status": "done", "startedAt": null, "result": null }),
            "c".into(),
            7.0,
        )
        .unwrap();
        assert_eq!(command["kind"], json!("run"));
        assert_eq!(command["runId"], json!("r"));
        assert_eq!(command["result"], Value::Null);
        assert_eq!(command["checks"], Value::Null);
        assert_eq!(command["itemId"], json!({ "$undefined": true }));
        assert_eq!(command["updatedAt"], json!(7));
        let patch = run_patch_from(command).unwrap();
        assert!(patch.get("startedAt").is_none());
        assert_eq!(patch["updatedAt"], json!(7));
        let started = run_patch_from(json!({ "status": "x", "startedAt": 3 })).unwrap();
        assert_eq!(started["startedAt"], json!(3));
        assert!(as_run_command(Value::Null, "c".into(), 1.0).is_err());
        assert!(run_patch_from(Value::Null).is_err());
    }

    #[test]
    fn report_ids() {
        assert_eq!(
            run_command_id(json!("r1"), "done".into()).unwrap(),
            "r1:row:done"
        );
        assert_eq!(
            run_command_id(json!({ "a": 1 }), "x".into()).unwrap(),
            "[object Object]:row:x"
        );
    }
}
