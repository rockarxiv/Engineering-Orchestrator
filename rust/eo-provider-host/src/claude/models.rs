//! Claude's live model list (`fetchClaudeModels`, `providers/capabilities.ts`): a session opened
//! only to read the `models` of the CLI's `initialize` answer, as the Agent SDK's
//! `supportedModels()` reads them, then closed. No prompt is sent, so no turn starts.

use std::collections::HashMap;
use std::time::Duration;

use claude_agent_sdk_rs::ClaudeClient;
use serde_json::{Map, Value, json};

use crate::node::NodeContext;

/// How long the CLI has to answer `initialize`. The TypeScript waits as long as the SDK does; a
/// CLI that never answers would otherwise hold the editor's question open for good.
const READ_TIMEOUT: Duration = Duration::from_millis(60_000);

const NO_MODELS: &str = "Claude returned no models. You may not be signed in on this machine — run `claude` in a terminal. You can still type a model name.";

/// `fetchClaudeModels(query, executablePath)`: `{ ok: true, models }` or `{ ok: false, reason }`;
/// never fails.
pub async fn fetch_models(executable: Option<&str>, node: &NodeContext) -> Value {
    let mut options = Map::new();
    options.insert("maxTurns".into(), json!(1));
    if let Some(executable) = executable.filter(|e| !e.is_empty()) {
        options.insert("pathToClaudeCodeExecutable".into(), json!(executable));
    }
    let env: HashMap<String, String> = node
        .env
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
        .collect();
    let sdk_options = match eo_claude_bridge::options::translate(&options, env) {
        Ok(sdk_options) => sdk_options,
        Err(error) => return could_not_ask(&error.to_string()),
    };
    let mut client = ClaudeClient::new(sdk_options);
    let asked = tokio::time::timeout(READ_TIMEOUT, async {
        client.connect().await.map_err(|error| error.to_string())?;
        Ok::<Value, String>(
            client
                .get_server_info()
                .and_then(|info| info.get("models").cloned())
                .unwrap_or(Value::Null),
        )
    })
    .await
    .unwrap_or_else(|_| Err("the CLI did not answer".into()));
    let _ = client.disconnect().await;
    match asked {
        Ok(models) => models_answer(&models),
        Err(error) => could_not_ask(&error),
    }
}

/// The answer read from the `initialize` answer's `models`: an empty list (or none) is a failure
/// to answer, not an answer, since an unauthenticated CLI answers with one.
pub fn models_answer(models: &Value) -> Value {
    let listed = match models {
        Value::Null => return json!({ "ok": false, "reason": NO_MODELS }),
        Value::Array(listed) => listed,
        _ => return could_not_ask("the CLI's models are not a list"),
    };
    if listed.is_empty() {
        return json!({ "ok": false, "reason": NO_MODELS });
    }
    let models: Vec<Value> = listed
        .iter()
        .map(|model| {
            let value = model.get("value").cloned().unwrap_or(Value::Null);
            let mut out = Map::new();
            out.insert("value".into(), value.clone());
            out.insert(
                "label".into(),
                model
                    .get("displayName")
                    .filter(|name| truthy(name))
                    .cloned()
                    .unwrap_or(value),
            );
            if let Some(description) = model.get("description").filter(|text| truthy(text)) {
                out.insert("description".into(), description.clone());
            }
            out.insert(
                "supportsEffort".into(),
                model
                    .get("supportsEffort")
                    .filter(|supports| !supports.is_null())
                    .cloned()
                    .unwrap_or(Value::Bool(false)),
            );
            out.insert(
                "effortLevels".into(),
                match model.get("supportedEffortLevels") {
                    Some(Value::Array(levels)) => Value::Array(levels.clone()),
                    _ => json!([]),
                },
            );
            Value::Object(out)
        })
        .collect();
    json!({ "ok": true, "models": models })
}

fn could_not_ask(error: &str) -> Value {
    json!({
        "ok": false,
        "reason": format!(
            "Could not ask Claude which models are available: {error}. You can still type a model name."
        ),
    })
}

/// JavaScript's truthiness, for the fields `||` and a spread test.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_read_as_fetch_claude_models_reads_it() {
        let answer = models_answer(&json!([
            { "value": "default", "displayName": "Default", "description": "The default model", "supportsEffort": true, "supportedEffortLevels": ["low", "high"] },
            { "value": "other", "displayName": "", "description": "" },
        ]));
        assert_eq!(
            answer,
            json!({ "ok": true, "models": [
                { "value": "default", "label": "Default", "description": "The default model", "supportsEffort": true, "effortLevels": ["low", "high"] },
                { "value": "other", "label": "other", "supportsEffort": false, "effortLevels": [] },
            ] })
        );
    }

    #[test]
    fn no_list_is_a_failure_to_answer() {
        assert_eq!(models_answer(&json!([]))["reason"], json!(NO_MODELS));
        assert_eq!(models_answer(&Value::Null)["ok"], json!(false));
    }
}
