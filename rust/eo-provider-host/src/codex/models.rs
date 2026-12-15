//! What EO asks Codex's app-server outside a turn: its models (`providers/codexModels.ts`), held
//! for a while (`cachedCodexModels`) and the cheapest of them priced (`smallModels.ts`); its plan
//! usage (`providers/codexUsage.ts`); and the side calls' home's model catalogue, which asking
//! for the models writes (EO-907).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tokio::sync::watch;

use super::app_server::{Connection, Launch, RpcError};
use crate::link::Link;
use crate::node::NodeContext;

const LIST_TIMEOUT: Duration = Duration::from_millis(15_000);
const USAGE_TIMEOUT: Duration = Duration::from_millis(30_000);
const CACHE_TTL: Duration = Duration::from_millis(10 * 60_000);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn connect(
    executable: &str,
    env: Option<Map<String, Value>>,
    node: &NodeContext,
    link: &Arc<Link>,
) -> Arc<Connection> {
    Connection::start(
        Launch {
            executable,
            args: Vec::new(),
            env: env.unwrap_or_else(|| node.env.clone()),
            cwd: &node.cwd,
            scope: None,
            fake: None,
        },
        link,
    )
}

/// `listAllModels`, its failures worded as `readModelsFromAppServer` words them.
async fn list_all(connection: &Connection) -> Result<Vec<Value>, String> {
    let worded = |error: RpcError| {
        if error.name == "AppServerExitedError"
            && let Some(exit) = connection.exited_now()
        {
            let stderr = crate::text::js_trim(&exit.stderr);
            if !stderr.is_empty() {
                return stderr.to_string();
            }
            let why = exit
                .signal
                .clone()
                .or_else(|| exit.code.map(|c| c.to_string()))
                .unwrap_or_else(|| "unknown".into());
            return format!("app-server exited before replying ({why})");
        }
        error.message
    };
    connection.initialize(Value::Null).await.map_err(worded)?;
    let mut models = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let result = connection
            .request(
                "model/list",
                Some(json!({ "cursor": cursor, "includeHidden": false })),
            )
            .await
            .map_err(worded)?;
        let Some(data) = result.get("data").and_then(Value::as_array) else {
            return Err("model/list returned an invalid response".into());
        };
        models.extend(data.iter().cloned());
        match result
            .get("nextCursor")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
        {
            Some(next) => cursor = json!(next),
            None => return Ok(models),
        }
    }
}

/// `readModelsFromAppServer`.
pub async fn read_models(
    executable: &str,
    env: Option<Map<String, Value>>,
    node: &NodeContext,
    link: &Arc<Link>,
    mut cancelled: watch::Receiver<bool>,
) -> Result<Vec<Value>, String> {
    if *cancelled.borrow() {
        return Err("model discovery was cancelled".into());
    }
    let connection = connect(executable, env, node, link);
    let outcome = tokio::select! {
        listed = list_all(&connection) => listed,
        () = tokio::time::sleep(LIST_TIMEOUT) => Err("model discovery timed out".into()),
        _ = cancelled.wait_for(|c| *c) => Err("model discovery was cancelled".into()),
    };
    connection.close();
    outcome
}

/// `toProviderModel`.
fn provider_model(model: &Value) -> Option<Value> {
    let value = match model
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
    {
        Some(m) => m.to_string(),
        None => model
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    };
    if value.is_empty() {
        return None;
    }
    let efforts: Vec<String> = model
        .get("supportedReasoningEfforts")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| {
                    e.get("reasoningEffort")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    let mut out = Map::new();
    out.insert("value".into(), json!(value));
    out.insert(
        "label".into(),
        json!(
            model
                .get("displayName")
                .and_then(Value::as_str)
                .filter(|d| !d.is_empty())
                .unwrap_or(&value)
        ),
    );
    if let Some(description) = model
        .get("description")
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty())
    {
        out.insert("description".into(), json!(description));
    }
    out.insert("supportsEffort".into(), json!(!efforts.is_empty()));
    out.insert("effortLevels".into(), json!(efforts));
    if model.get("isDefault").and_then(Value::as_bool) == Some(true) {
        out.insert("isDefault".into(), json!(true));
    }
    Some(Value::Object(out))
}

/// `fetchCodexModels`.
pub async fn fetch_models(executable: Option<&str>, node: &NodeContext, link: &Arc<Link>) -> Value {
    let Some(executable) = executable.filter(|e| !e.is_empty()) else {
        return json!({ "ok": false, "reason": "The Codex CLI is not installed. You can still type a model name." });
    };
    match read_models(executable, None, node, link, watch::channel(false).1).await {
        Ok(models) => {
            let models: Vec<Value> = models
                .iter()
                .filter(|m| m.get("hidden").and_then(Value::as_bool) != Some(true))
                .filter_map(provider_model)
                .collect();
            if models.is_empty() {
                return json!({ "ok": false, "reason": "Codex returned no models. You may not be signed in on this machine. You can still type a model name." });
            }
            json!({ "ok": true, "models": models })
        }
        Err(error) => {
            json!({ "ok": false, "reason": format!("Could not ask Codex which models are available: {error}. You can still type a model name.") })
        }
    }
}

/// `sharedCodexModels`: a list that was had is kept for ten minutes, per executable.
static CACHE: LazyLock<Mutex<HashMap<String, (Instant, Value)>>> = LazyLock::new(Mutex::default);

pub async fn cached_models(
    executable: Option<&str>,
    node: &NodeContext,
    link: &Arc<Link>,
) -> Value {
    let key = executable.unwrap_or("").to_string();
    if let Some((at, list)) = lock(&CACHE).get(&key)
        && at.elapsed() < CACHE_TTL
    {
        return list.clone();
    }
    let list = fetch_models(executable, node, link).await;
    if list.get("ok") == Some(&json!(true)) {
        lock(&CACHE).insert(key, (Instant::now(), list.clone()));
    }
    list
}

/// `defaultSmallModel`. Claude's default is `DEFAULT_CLAUDE_SMALL_MODEL`, which Node sends: one
/// spelling of it, in `packages/core`.
pub async fn default_small_model(
    backend: &str,
    claude_default: &str,
    executable: Option<&str>,
    node: &NodeContext,
    link: &Arc<Link>,
) -> Value {
    match backend {
        "claude" => {
            json!({ "model": claude_default, "note": format!("EO's default for Claude, {claude_default}.") })
        }
        "codex" => {
            let listed = cached_models(executable, node, link).await;
            if listed.get("ok") != Some(&json!(true)) {
                let reason = listed.get("reason").and_then(Value::as_str).unwrap_or("");
                return json!({ "model": null, "note": format!("The smallest model the Codex runtime reports, which it could not be asked: {reason}") });
            }
            let models = listed
                .get("models")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            match super::pricing::smallest_model(&models) {
                None => {
                    json!({ "model": null, "note": "The smallest model the Codex runtime reports — none of the ones it reports has a price EO knows, so Codex's own default is used." })
                }
                Some(smallest) => {
                    json!({ "model": smallest, "note": format!("The smallest model the Codex runtime reports, {smallest}.") })
                }
            }
        }
        _ => json!({ "model": null, "note": "This backend has no small model of its own." }),
    }
}

/// `defaultAgentModel`.
pub async fn default_agent_model(
    backend: &str,
    executable: Option<&str>,
    node: &NodeContext,
    link: &Arc<Link>,
) -> Value {
    if backend != "codex" {
        return Value::Null;
    }
    let listed = cached_models(executable, node, link).await;
    listed
        .get("models")
        .and_then(Value::as_array)
        .and_then(|m| {
            m.iter()
                .find(|m| m.get("isDefault").and_then(Value::as_bool) == Some(true))
        })
        .and_then(|m| m.get("value").cloned())
        .unwrap_or(Value::Null)
}

/// `listModelsInSideCallHome`: null when it was asked, or why it could not be.
pub async fn list_in_side_call_home(
    executable: Option<&str>,
    home: &str,
    node: &NodeContext,
    link: &Arc<Link>,
    cancelled: watch::Receiver<bool>,
) -> Option<String> {
    let Some(executable) = executable else {
        return Some("the Codex CLI is not installed".into());
    };
    let options = super::options::side_call_env(home, node);
    read_models(executable, options, node, link, cancelled)
        .await
        .err()
}

/// `readCodexPlanUsage`.
pub async fn plan_usage(executable: Option<&str>, node: &NodeContext, link: &Arc<Link>) -> Value {
    let Some(executable) = executable.filter(|e| !e.is_empty()) else {
        return json!({ "ok": false });
    };
    let connection = connect(executable, None, node, link);
    let answer = tokio::time::timeout(USAGE_TIMEOUT, async {
        connection.initialize(Value::Null).await.ok()?;
        connection
            .request("account/rateLimits/read", None)
            .await
            .ok()
    })
    .await
    .ok()
    .flatten();
    connection.close();
    answer.map_or_else(|| json!({ "ok": false }), |a| usage_answer(&a))
}

/// `codexUsageAnswer`.
pub fn usage_answer(answer: &Value) -> Value {
    if !answer.is_object() {
        return json!({ "ok": false });
    }
    let by_id = answer
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty());
    let buckets: Vec<Value> = match by_id {
        Some(by_id) => crate::attachments::js_keys(by_id)
            .into_iter()
            .map(|k| by_id[k.as_str()].clone())
            .collect(),
        None => vec![answer.get("rateLimits").cloned().unwrap_or(Value::Null)],
    };
    let mut readings = Vec::new();
    for bucket in buckets {
        if let Some(snapshot) = super::translate::rate_limit_snapshot_of(Some(&bucket)) {
            readings.extend(super::events::rate_limit_readings(&snapshot));
        }
    }
    if readings.is_empty() {
        return json!({ "ok": false });
    }
    json!({ "ok": true, "limitsApply": true, "readings": readings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_usage_buckets() {
        let answer = json!({ "rateLimits": { "limitId": "codex", "primary": { "usedPercent": 10, "windowDurationMins": 300, "resetsAt": 1 } } });
        assert_eq!(
            usage_answer(&answer)["readings"][0]["window"],
            json!("5_hour")
        );
        assert_eq!(usage_answer(&json!({})), json!({ "ok": false }));
        assert_eq!(
            provider_model(
                &json!({ "id": "x", "displayName": "", "supportedReasoningEfforts": [{ "reasoningEffort": "low" }], "isDefault": true })
            ),
            Some(
                json!({ "value": "x", "label": "x", "supportsEffort": true, "effortLevels": ["low"], "isDefault": true })
            )
        );
    }
}
