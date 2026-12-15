//! The contract's request schemas for the core's channels (`packages/core/src/ipc.ts`), as zod
//! parses them: unknown keys dropped, `.default(...)` filled in, and each refusal in zod's own
//! words and order.

use serde_json::{Map, Value, json};

use crate::ported::{expected, object};

/// What a check answers: the payload as the handler receives it, or zod's issues.
pub type Checked<T> = Result<T, Vec<String>>;

pub(super) fn string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.boolean().default(false)`.
pub(super) fn flag(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<bool> {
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
pub(super) fn text_or(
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

pub(super) fn done<T>(value: Option<T>, issues: Vec<String>) -> Checked<T> {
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

/// Who asked, as the door stamped it (`ACTING_DEVICE`: `z.string().max(100).nullable().optional()`):
/// absent on a desktop's own window, `null` for the operator's key, or a signed-in device.
#[derive(Debug, Clone, PartialEq)]
pub enum Acting {
    Absent,
    Operator,
    Device(String),
}

pub(super) fn acting(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Acting> {
    match fields.get("actingDeviceId") {
        None => Some(Acting::Absent),
        Some(Value::Null) => Some(Acting::Operator),
        // zod's `.max(100)` counts code points, not `.length`'s UTF-16 units (rust/W8.md M1a).
        Some(Value::String(device)) if device.chars().count() > 100 => {
            issues.push("Too big: expected string to have <=100 characters".into());
            None
        }
        Some(Value::String(device)) => Some(Acting::Device(device.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `items:move`'s payload.
pub struct Move {
    pub acting: Acting,
    pub item_id: String,
    pub to_step_id: String,
    pub to_pipeline_id: Option<String>,
    pub cancel_active_run: bool,
    pub comment: String,
}

/// `items:move`: `{ ...ACTING_DEVICE, itemId, toStepId, toPipelineId?: string,
/// cancelActiveRun: default false, comment: default "" }`.
pub fn move_item(payload: Option<&Value>) -> Checked<Move> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let acting = acting(fields, &mut issues);
    let item_id = string(fields, "itemId", &mut issues);
    let to_step_id = string(fields, "toStepId", &mut issues);
    let to_pipeline_id = match fields.get("toPipelineId") {
        None => Some(None),
        Some(Value::String(id)) => Some(Some(id.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let cancel = flag(fields, "cancelActiveRun", &mut issues);
    let comment = text_or(fields, "comment", "", &mut issues);
    let checked = match (acting, item_id, to_step_id, to_pipeline_id, cancel, comment) {
        (
            Some(acting),
            Some(item_id),
            Some(to_step_id),
            Some(to_pipeline_id),
            Some(cancel_active_run),
            Some(comment),
        ) => Some(Move {
            acting,
            item_id,
            to_step_id,
            to_pipeline_id,
            cancel_active_run,
            comment,
        }),
        _ => None,
    };
    done(checked, issues)
}

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// `items:moveToVersion`'s payload.
pub struct MoveToVersion {
    pub acting: Acting,
    pub item_id: String,
    pub version: Value,
    pub comment: String,
}

/// `items:moveToVersion`: `{ ...ACTING_DEVICE, itemId, version: z.number().int().positive(),
/// comment: default "" }`.
pub fn move_to_version(payload: Option<&Value>) -> Checked<MoveToVersion> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let acting = acting(fields, &mut issues);
    let item_id = string(fields, "itemId", &mut issues);
    let version = match fields.get("version") {
        Some(Value::Number(number)) => {
            let version = number.as_f64().unwrap_or(f64::NAN);
            if version.fract() != 0.0 || !version.is_finite() {
                issues.push("Invalid input: expected int, received number".into());
                None
            } else if version > MAX_SAFE_INTEGER {
                issues.push("Too big: expected int to be <=9007199254740991".into());
                None
            } else if version < -MAX_SAFE_INTEGER {
                issues.push("Too small: expected int to be >=-9007199254740991".into());
                None
            } else if version <= 0.0 {
                issues.push("Too small: expected number to be >0".into());
                None
            } else {
                Some(Value::Number(number.clone()))
            }
        }
        other => {
            issues.push(expected("number", other));
            None
        }
    };
    let comment = text_or(fields, "comment", "", &mut issues);
    let checked = match (acting, item_id, version, comment) {
        (Some(acting), Some(item_id), Some(version), Some(comment)) => Some(MoveToVersion {
            acting,
            item_id,
            version,
            comment,
        }),
        _ => None,
    };
    done(checked, issues)
}

/// `items:decide`'s payload.
pub struct Decide {
    pub acting: Acting,
    pub acting_agent_id: Option<String>,
    pub item_id: String,
    pub result_key: String,
    pub comment: String,
}

/// `ACTING_AGENT`: `z.string().max(100).optional()`.
pub(super) fn acting_agent(
    fields: &Map<String, Value>,
    issues: &mut Vec<String>,
) -> Option<Option<String>> {
    match fields.get("actingAgentId") {
        None => Some(None),
        // In code points, as zod counts them.
        Some(Value::String(agent)) if agent.chars().count() > 100 => {
            issues.push("Too big: expected string to have <=100 characters".into());
            None
        }
        Some(Value::String(agent)) => Some(Some(agent.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `items:decide`: `{ ...ACTING_DEVICE, ...ACTING_AGENT, itemId, resultKey,
/// comment: default "" }`.
pub fn decide(payload: Option<&Value>) -> Checked<Decide> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let acting = acting(fields, &mut issues);
    let acting_agent_id = acting_agent(fields, &mut issues);
    let item_id = string(fields, "itemId", &mut issues);
    let result_key = string(fields, "resultKey", &mut issues);
    let comment = text_or(fields, "comment", "", &mut issues);
    let checked = match (acting, acting_agent_id, item_id, result_key, comment) {
        (Some(acting), Some(acting_agent_id), Some(item_id), Some(result_key), Some(comment)) => {
            Some(Decide {
                acting,
                acting_agent_id,
                item_id,
                result_key,
                comment,
            })
        }
        _ => None,
    };
    done(checked, issues)
}

/// `items:delete`: `{ itemId, cancelActiveRun, deleteInJira, discardUncommitted }`, each flag
/// `z.boolean().default(false)`.
pub fn delete_item(payload: Option<&Value>) -> Checked<super::removals::DeleteItem> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let item_id = string(fields, "itemId", &mut issues);
    let cancel = flag(fields, "cancelActiveRun", &mut issues);
    let jira = flag(fields, "deleteInJira", &mut issues);
    let discard = flag(fields, "discardUncommitted", &mut issues);
    let checked = match (item_id, cancel, jira, discard) {
        (
            Some(item_id),
            Some(cancel_active_run),
            Some(delete_in_jira),
            Some(discard_uncommitted),
        ) => Some(super::removals::DeleteItem {
            item_id,
            cancel_active_run,
            delete_in_jira,
            discard_uncommitted,
        }),
        _ => None,
    };
    done(checked, issues)
}

// ── The repository index channels and the record's offer (F1b) ──

/// `RepositoryIndexRefSchema`: `{ id: z.string().min(1) }`.
pub fn index_ref(payload: Option<&Value>) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = match fields.get("id") {
        Some(Value::String(id)) if id.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".into());
            None
        }
        _ => string(fields, "id", &mut issues),
    };
    done(id, issues)
}

/// `record:work`'s payload.
pub struct RecordWork {
    pub device_id: String,
    pub capacity: i64,
    pub blocked_runtimes: Vec<String>,
}

/// `record:work`: `{ deviceId: z.string().min(1), capacity:
/// z.number().int().nonnegative().default(1), blockedRuntimes:
/// z.array(RuntimeIdSchema).optional() }`.
pub fn record_work(payload: Option<&Value>) -> Checked<RecordWork> {
    const SAFE: f64 = 9_007_199_254_740_991.0;
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let device_id = match fields.get("deviceId") {
        Some(Value::String(id)) if id.is_empty() => {
            issues.push("Too small: expected string to have >=1 characters".into());
            None
        }
        _ => string(fields, "deviceId", &mut issues),
    };
    let capacity = match fields.get("capacity") {
        None => Some(1),
        Some(Value::Number(number)) => {
            let value = number.as_f64().unwrap_or(f64::NAN);
            if value.fract() != 0.0 || !value.is_finite() {
                issues.push("Invalid input: expected int, received number".into());
                None
            } else if value > SAFE {
                issues.push("Too big: expected int to be <=9007199254740991".into());
                None
            } else if value < -SAFE {
                issues.push("Too small: expected int to be >=-9007199254740991".into());
                None
            } else if value < 0.0 {
                issues.push("Too small: expected number to be >=0".into());
                None
            } else {
                Some(value as i64)
            }
        }
        other => {
            issues.push(expected("number", other));
            None
        }
    };
    let blocked = match fields.get("blockedRuntimes") {
        None => Some(Vec::new()),
        Some(Value::Array(runtimes)) => {
            let before = issues.len();
            let found: Vec<String> = runtimes
                .iter()
                .filter_map(|runtime| match runtime.as_str() {
                    Some(id @ ("claude" | "codex")) => Some(id.to_owned()),
                    _ => {
                        issues.push("Invalid option: expected one of \"claude\"|\"codex\"".into());
                        None
                    }
                })
                .collect();
            (issues.len() == before).then_some(found)
        }
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    let checked = match (device_id, capacity, blocked) {
        (Some(device_id), Some(capacity), Some(blocked_runtimes)) => Some(RecordWork {
            device_id,
            capacity,
            blocked_runtimes,
        }),
        _ => None,
    };
    done(checked, issues)
}

// ── The assistant's and a module's scenario chat's channels (S13b) ──

/// `{ <key>: z.string() }`: `assist:stop`, `assist:remove` (`conversationId`) and
/// `scenario:clear` (`moduleId`).
pub fn one_string(payload: Option<&Value>, key: &str) -> Checked<String> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let value = string(fields, key, &mut issues);
    done(value, issues)
}

/// zod's own check of `z.array(z.string())`: each element that is not a string, in order.
pub(super) fn strings_of(items: &[Value], issues: &mut Vec<String>) -> Option<Vec<String>> {
    let before = issues.len();
    let found: Vec<String> = items
        .iter()
        .filter_map(|item| match item {
            Value::String(text) => Some(text.clone()),
            other => {
                issues.push(expected("string", Some(other)));
                None
            }
        })
        .collect();
    (issues.len() == before).then_some(found)
}

/// `assist:removeMany`: `{ conversationIds: z.array(z.string()).min(1) }`.
pub fn conversation_ids(payload: Option<&Value>) -> Checked<Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let ids = match fields.get("conversationIds") {
        Some(Value::Array(items)) if items.is_empty() => {
            issues.push("Too small: expected array to have >=1 items".into());
            None
        }
        Some(Value::Array(items)) => strings_of(items, &mut issues),
        other => {
            issues.push(expected("array", other));
            None
        }
    };
    done(ids, issues)
}

/// What `assist:send` and `scenario:send` are handed, with zod's defaults filled in.
pub struct Send {
    /// `scenario:send`'s module; `None` for the assistant's.
    pub module_id: Option<String>,
    /// `PageDescriptorSchema`'s `{ route, params }`, unknown keys dropped; `Null` for a scenario.
    pub page: Value,
    pub conversation_id: Option<String>,
    pub body: String,
    /// `None`: absent, which the handlers read as none.
    pub attachment_ids: Option<Vec<String>>,
    pub interrupt: bool,
}

/// `.min(min).max(max)` on a string, counting what zod 4 counts here: code points.
fn sized(text: &str, min: usize, max: usize, issues: &mut Vec<String>) -> bool {
    let length = text.chars().count();
    if length < min {
        issues.push(format!(
            "Too small: expected string to have >={min} characters"
        ));
        return false;
    }
    if length > max {
        issues.push(format!(
            "Too big: expected string to have <={max} characters"
        ));
        return false;
    }
    true
}

/// `PageDescriptorSchema`: `{ route: z.string().min(1).max(200), params:
/// z.record(z.string().min(1).max(64), z.string().min(1).max(200)).default({}) }`. A key that
/// fails is "Invalid key in record", and its value is not read.
fn page(fields: &Map<String, Value>, issues: &mut Vec<String>) -> Option<Value> {
    let page = match fields.get("page") {
        Some(Value::Object(page)) => page,
        other => {
            issues.push(expected("object", other));
            return None;
        }
    };
    let before = issues.len();
    let route = match page.get("route") {
        Some(Value::String(route)) => sized(route, 1, 200, issues).then(|| route.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let params = match page.get("params") {
        None => Some(Map::new()),
        Some(Value::Object(params)) => {
            let mut kept = Map::new();
            for (key, value) in params {
                let length = key.chars().count();
                if !(1..=64).contains(&length) {
                    issues.push("Invalid key in record".into());
                    continue;
                }
                match value {
                    Value::String(text) => {
                        if sized(text, 1, 200, issues) {
                            kept.insert(key.clone(), value.clone());
                        }
                    }
                    other => issues.push(expected("string", Some(other))),
                }
            }
            Some(kept)
        }
        other => {
            issues.push(expected("record", other));
            None
        }
    };
    if issues.len() > before {
        return None;
    }
    Some(json!({ "route": route?, "params": params? }))
}

/// `z.string().nullable()`.
pub(super) fn nullable_string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Vec<String>,
) -> Option<Option<String>> {
    match fields.get(key) {
        Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.array(z.string()).max(8).optional()`: more than eight is the one issue said.
pub(super) fn attachment_ids(
    fields: &Map<String, Value>,
    issues: &mut Vec<String>,
) -> Option<Option<Vec<String>>> {
    match fields.get("attachmentIds") {
        None => Some(None),
        Some(Value::Array(items)) if items.len() > 8 => {
            issues.push("Too big: expected array to have <=8 items".into());
            None
        }
        Some(Value::Array(items)) => strings_of(items, issues).map(Some),
        other => {
            issues.push(expected("array", other));
            None
        }
    }
}

/// `assist:send` (`page` first) and `scenario:send` (`moduleId` first): `conversationId:
/// z.string().nullable()`, `body: z.string().default("")`, the files, and `interrupt:
/// z.boolean().default(false)`.
fn send(payload: Option<&Value>, scenario: bool) -> Checked<Send> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let (module_id, page) = if scenario {
        (
            string(fields, "moduleId", &mut issues).map(Some),
            Some(Value::Null),
        )
    } else {
        (Some(None), page(fields, &mut issues))
    };
    let conversation_id = nullable_string(fields, "conversationId", &mut issues);
    let body = text_or(fields, "body", "", &mut issues);
    let attachment_ids = attachment_ids(fields, &mut issues);
    let interrupt = flag(fields, "interrupt", &mut issues);
    let checked = match (
        module_id,
        page,
        conversation_id,
        body,
        attachment_ids,
        interrupt,
    ) {
        (
            Some(module_id),
            Some(page),
            Some(conversation_id),
            Some(body),
            Some(attachment_ids),
            Some(interrupt),
        ) => Some(Send {
            module_id,
            page,
            conversation_id,
            body,
            attachment_ids,
            interrupt,
        }),
        _ => None,
    };
    done(checked, issues)
}

/// `assist:send`.
pub fn assist_send(payload: Option<&Value>) -> Checked<Send> {
    send(payload, false)
}

/// `scenario:send`.
pub fn scenario_send(payload: Option<&Value>) -> Checked<Send> {
    send(payload, true)
}
