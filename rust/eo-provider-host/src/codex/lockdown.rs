//! A Codex side call locked down to answering (EO-477, `providers/codexSideCallLockdown.ts`): the
//! feature switches that take its tools away, and the one-model catalogue that takes away the
//! ones a model's catalogue entry would bring.

use std::fs;

use serde_json::{Map, Value, json};

use crate::attachments::js_keys;

/// `CODEX_SIDE_CALL_SWITCHES.features`, in its order.
pub const FEATURES_OFF: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "sleep_tool",
    "code_mode_host",
    "multi_agent",
    "view_image",
    "image_generation",
    "apps",
    "plugins",
    "skill_search",
    "goals",
    "browser_use",
    "computer_use",
    "in_app_browser",
    "tool_suggest",
    "default_mode_request_user_input",
];

/// `CODEX_SIDE_CALL_SWITCHES.skills`.
pub fn skills_off() -> Value {
    json!({ "include_instructions": false, "bundled": { "enabled": false } })
}

const TOOL_BEARING_KEYS: &[&str] = &["tool_mode", "multi_agent_version", "apply_patch_tool_type"];

/// A catalogue written for one call, and removed with it.
pub struct Catalog {
    pub path: String,
    directory: String,
}

impl Catalog {
    pub fn remove(&self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub enum Written {
    Ok(Catalog),
    NoModel(String),
    Unlisted(String),
}

fn read_entry(cache: &str, model: &str) -> Option<Map<String, Value>> {
    let parsed: Value = serde_json::from_str(&fs::read_to_string(cache).ok()?).ok()?;
    parsed
        .get("models")?
        .as_array()?
        .iter()
        .find(|c| c.get("slug").and_then(Value::as_str) == Some(model))?
        .as_object()
        .cloned()
}

/// `mkdtempSync(join(tmpdir(), prefix))`, under Node's `os.tmpdir()`.
pub fn temp_directory(tmp: &str, prefix: &str) -> std::io::Result<String> {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    for _ in 0..100 {
        let random = super::uuid::v7();
        let suffix: String = random
            .bytes()
            .rev()
            .filter(u8::is_ascii_hexdigit)
            .take(6)
            .map(|b| CHARS[(b as usize * 7) % CHARS.len()] as char)
            .collect();
        let path = crate::paths::join(&[tmp, &format!("{prefix}{suffix}")]);
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no free temporary name"))
}

/// Node's `os.tmpdir()`, from its environment.
pub fn node_tmpdir(env: &Map<String, Value>) -> String {
    let named = ["TMPDIR", "TMP", "TEMP"].iter().find_map(|k| {
        env.get(*k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
    });
    let path = named.unwrap_or(if cfg!(windows) {
        "C:\\Windows\\Temp"
    } else {
        "/tmp"
    });
    if path.len() > 1 && path.ends_with(['/', '\\']) {
        path[..path.len() - 1].to_string()
    } else {
        path.to_string()
    }
}

/// `writeSideCallCatalog`.
pub fn write_catalog(
    model: Option<&str>,
    caches: &[String],
    listing_failed: Option<&str>,
    tmp: &str,
) -> Result<Written, String> {
    let Some(model) = model else {
        return Ok(Written::NoModel("A Codex side call needs a model EO can name, to switch that model's tools off, and none was named: set the small model on the Runtimes tab, or a model on the system agent for its consolidation.".into()));
    };
    let entry = caches.iter().find_map(|cache| read_entry(cache, model));
    let Some(entry) = entry else {
        return Ok(Written::Unlisted(match listing_failed {
            None => format!(
                "EO's Codex runtime does not list {model} in its model catalogue for this sign-in, so EO cannot switch its tools off and did not make the call. Choose a model the Runtimes tab lists for Codex: as the small model there, or as the system agent's model for its consolidation."
            ),
            Some(failed) => format!(
                "EO could not ask its Codex runtime for its model catalogue ({failed}), so it cannot switch the tools of {model} off and did not make the call. Check that Codex is installed and signed in on the Runtimes tab, then try again."
            ),
        }));
    };
    // `{ ...entry, experimental_supported_tools: [] }`, keys as JavaScript lists them.
    let mut locked = Map::new();
    for key in js_keys(&entry) {
        locked.insert(key.clone(), entry[key.as_str()].clone());
    }
    locked.insert("experimental_supported_tools".into(), json!([]));
    for key in TOOL_BEARING_KEYS {
        locked.shift_remove(*key);
    }
    let directory = temp_directory(tmp, "eo-side-call-catalog-").map_err(|e| e.to_string())?;
    let path = crate::paths::join(&[&directory, "models.json"]);
    fs::write(&path, json!({ "models": [locked] }).to_string()).map_err(|e| e.to_string())?;
    Ok(Written::Ok(Catalog { path, directory }))
}
