//! The contract's request schemas for the core's channels (`packages/core/src/ipc.ts`), as zod
//! parses them: unknown keys dropped, `.default(...)` filled in, and each refusal in zod's own
//! words and order.

use serde_json::{Map, Value, json};

use crate::ported::{expected, object};

/// What a check answers: the payload as the handler receives it, or zod's issues.
pub type Checked<T> = Result<T, Vec<String>>;

fn string(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.boolean().default(false)`.
fn flag(fields: &Map<String, Value>, key: &str, issues: &mut Vec<String>) -> Option<bool> {
    match fields.get(key) {
        None => Some(false),
        Some(Value::Bool(flag)) => Some(*flag),
        other => {
            issues.push(expected("boolean", other));
            None
        }
    }
}

/// `z.string().default(default)`.
fn text_or(
    fields: &Map<String, Value>,
    key: &str,
    default: &str,
    issues: &mut Vec<String>,
) -> Option<String> {
    match fields.get(key) {
        None => Some(default.to_owned()),
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

fn done<T>(value: Option<T>, issues: Vec<String>) -> Checked<T> {
    match value {
        Some(value) if issues.is_empty() => Ok(value),
        _ => Err(issues),
    }
}

/// `runs:cancel`: `z.object({ runId: z.string() })`.
pub fn run_id(payload: Option<&Value>) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let run_id = string(fields, "runId", &mut issues);
    done(run_id, issues)
}

/// `engine:pause`: `z.object({ cancelRunning: z.boolean().default(false) })`.
pub fn pause(payload: Option<&Value>) -> Checked<bool> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let cancel = flag(fields, "cancelRunning", &mut issues);
    done(cancel, issues)
}

/// `items:hold`'s payload.
pub struct Hold {
    pub item_id: String,
    pub cancel_active_run: bool,
    pub comment: String,
}

/// `items:hold`: `{ itemId: z.string(), cancelActiveRun: z.boolean().default(false),
/// comment: z.string().default("") }`.
pub fn hold(payload: Option<&Value>) -> Checked<Hold> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = string(fields, "itemId", &mut issues);
    let cancel = flag(fields, "cancelActiveRun", &mut issues);
    let comment = text_or(fields, "comment", "", &mut issues);
    let hold = match (item_id, cancel, comment) {
        (Some(item_id), Some(cancel_active_run), Some(comment)) => Some(Hold {
            item_id,
            cancel_active_run,
            comment,
        }),
        _ => None,
    };
    done(hold, issues)
}

/// `items:resume`: `{ itemId: z.string(), cancelActiveRun: z.boolean().default(false) }`.
pub fn resume(payload: Option<&Value>) -> Checked<(String, bool)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = string(fields, "itemId", &mut issues);
    let cancel = flag(fields, "cancelActiveRun", &mut issues);
    done(item_id.zip(cancel), issues)
}

/// `MEMORY_SCOPE_KINDS`.
const SCOPE_KINDS: [&str; 3] = ["project", "workspace", "container"];

/// `memory:consolidateNow`: `{ scope: MemoryScopeSchema }`, the scope `{ kind, id }` with nothing
/// else on it.
pub fn consolidate_now(payload: Option<&Value>) -> Checked<Value> {
    let fields = object(payload)?;
    let scope = object(fields.get("scope"))?;
    let mut issues = Vec::new();
    let kind = match scope.get("kind") {
        Some(Value::String(kind)) if SCOPE_KINDS.contains(&kind.as_str()) => Some(kind.clone()),
        _ => {
            issues.push(format!(
                "Invalid option: expected one of {}",
                SCOPE_KINDS
                    .iter()
                    .map(|kind| format!("\"{kind}\""))
                    .collect::<Vec<_>>()
                    .join("|")
            ));
            None
        }
    };
    let id = match scope.get("id") {
        Some(Value::String(id)) if id.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".into());
            None
        }
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    done(
        kind.zip(id)
            .map(|(kind, id)| json!({ "kind": kind, "id": id })),
        issues,
    )
}

/// `projects:archive`: `{ projectId: z.string(), confirm: z.boolean().default(false) }`.
pub fn archive(payload: Option<&Value>) -> Checked<(String, bool)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let project_id = string(fields, "projectId", &mut issues);
    let confirm = flag(fields, "confirm", &mut issues);
    done(project_id.zip(confirm), issues)
}

/// `projects:restore`: `{ projectId: z.string() }`.
pub fn restore(payload: Option<&Value>) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let project_id = string(fields, "projectId", &mut issues);
    done(project_id, issues)
}

/// `agents:archive` and `agents:delete`: `{ id: z.string(), confirm: z.boolean().default(false) }`.
pub fn agent_removal(payload: Option<&Value>) -> Checked<(String, bool)> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = string(fields, "id", &mut issues);
    let confirm = flag(fields, "confirm", &mut issues);
    done(id.zip(confirm), issues)
}
