//! What a turn reads from the Node process the TypeScript adapter ran in, sent with each turn
//! because it is Node's to know and can change between turns: its environment (`process.env`,
//! which a test stubs and the TypeScript SDK writes into), `process.execPath`, `process.cwd()`,
//! `os.homedir()`, the login shell's PATH (`agentSpawnPath`, EO-906), and which binaries EO's
//! own stdio servers run on (`useEoMcpServerBinary`, `useMcpSupervisorBinary`).

use serde_json::{Map, Value};

#[derive(Debug, Clone, Default)]
pub struct NodeContext {
    pub env: Map<String, Value>,
    pub exec_path: String,
    pub cwd: String,
    pub home: String,
    pub spawn_path: Option<String>,
    pub eo_binary: Option<String>,
    /// The Rust MCP supervisor and the script it stands in for.
    pub supervisor: Option<(String, String)>,
}

impl NodeContext {
    pub fn read(value: Option<&Value>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        let text = |k: &str| value.get(k).and_then(Value::as_str).map(str::to_string);
        Self {
            env: value
                .get("env")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            exec_path: text("execPath").unwrap_or_default(),
            cwd: text("cwd").unwrap_or_default(),
            home: text("home").unwrap_or_default(),
            spawn_path: text("spawnPath"),
            eo_binary: text("eoBinary"),
            supervisor: value.get("supervisor").and_then(|s| {
                Some((
                    s.get("binary")?.as_str()?.to_string(),
                    s.get("script")?.as_str()?.to_string(),
                ))
            }),
        }
    }
}
