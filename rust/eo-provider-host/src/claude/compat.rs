//! `providers/claudeCompatibility.ts`: the settings files the CLI loads, and the defaults the
//! pinned CLIs changed, held to what the pin before each did (EO-599, EO-644, EO-774, EO-889).

use std::collections::HashMap;
use std::fs;

use serde_json::Value;

use crate::paths;

pub type Env = HashMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sources {
    None,
    Project,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    GlobalConfig,
    UserSettings,
    ProjectSettings,
    LocalSettings,
    PolicySettings,
}

#[derive(Debug, Clone)]
pub struct Layer {
    pub source: Source,
    pub path: String,
    /// The `env` block's string values, in the file's order.
    pub env: Vec<(String, String)>,
    pub model: Option<String>,
    pub plugins: Vec<String>,
}

fn read_text(path: &str) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn layer_from(source: Source, path: String) -> Option<Layer> {
    let text = read_text(&path)?;
    let parsed: Value = serde_json::from_str(&text).ok()?;
    let object = parsed.as_object()?;
    let env = object
        .get("env")
        .and_then(Value::as_object)
        .map(|env| {
            crate::attachments::js_keys(env)
                .into_iter()
                .filter_map(|k| env[k.as_str()].as_str().map(|v| (k.clone(), v.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let model = object
        .get("model")
        .and_then(Value::as_str)
        .map(crate::text::js_trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    let plugins = object
        .get("enabledPlugins")
        .and_then(Value::as_object)
        .map(|p| {
            crate::attachments::js_keys(p)
                .into_iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    Some(Layer {
        source,
        path,
        env,
        model,
        plugins,
    })
}

/// `claudeManagedSettingsDirectory`.
fn managed_directory() -> Option<&'static str> {
    if cfg!(target_os = "linux") {
        Some("/etc/claude-code")
    } else if cfg!(target_os = "macos") {
        Some("/Library/Application Support/ClaudeCode")
    } else if cfg!(windows) {
        Some("C:\\Program Files\\ClaudeCode")
    } else {
        None
    }
}

fn set(value: Option<&String>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

/// `claudeSettingsLayers`: the files the CLI will load for this turn, in the order it lays them.
pub fn settings_layers(cwd: &str, env: &Env, sources: Sources, home: &str) -> Vec<Layer> {
    let all = sources == Sources::All;
    let home = env
        .get("HOME")
        .filter(|h| !h.is_empty())
        .map(String::as_str)
        .unwrap_or(home);
    let config_dir = env.get("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty());
    let mut layers: Vec<Option<Layer>> = vec![
        layer_from(
            Source::GlobalConfig,
            match config_dir {
                Some(dir) => paths::join(&[dir, ".claude.json"]),
                None => paths::join(&[home, ".claude.json"]),
            },
        ),
        if all {
            let base = config_dir
                .cloned()
                .unwrap_or_else(|| paths::join(&[home, ".claude"]));
            layer_from(Source::UserSettings, paths::join(&[&base, "settings.json"]))
        } else {
            None
        },
        if sources != Sources::None {
            layer_from(
                Source::ProjectSettings,
                paths::join(&[cwd, ".claude", "settings.json"]),
            )
        } else {
            None
        },
        if all {
            layer_from(
                Source::LocalSettings,
                paths::join(&[cwd, ".claude", "settings.local.json"]),
            )
        } else {
            None
        },
    ];
    if let Some(managed) = managed_directory() {
        layers.push(layer_from(
            Source::PolicySettings,
            paths::join(&[managed, "managed-settings.json"]),
        ));
        let drop_ins = paths::join(&[managed, "managed-settings.d"]);
        let mut names: Vec<String> = fs::read_dir(&drop_ins)
            .map(|read| {
                read.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.ends_with(".json"))
                    .collect()
            })
            .unwrap_or_default();
        names.sort_by(|a, b| crate::text::js_order(a, b));
        for name in names {
            layers.push(layer_from(
                Source::PolicySettings,
                paths::join(&[&drop_ins, &name]),
            ));
        }
    }
    layers.into_iter().flatten().collect()
}

/// `effectiveClaudeEnvironment`: the spawn environment with every loaded file's `env` over it.
pub fn effective_environment(spawn_env: &Env, layers: &[Layer]) -> Env {
    let mut effective = spawn_env.clone();
    for layer in layers {
        for (k, v) in &layer.env {
            effective.insert(k.clone(), v.clone());
        }
    }
    effective
}

fn effective_model(explicit: Option<&str>, effective: &Env, layers: &[Layer]) -> Option<String> {
    let named = explicit
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or_else(|| {
            effective
                .get("ANTHROPIC_MODEL")
                .filter(|m| !m.is_empty())
                .cloned()
        })
        .or_else(|| layers.iter().rev().find_map(|l| l.model.clone()))?;
    let lower = named.to_lowercase();
    let alias = lower.strip_suffix("[1m]").unwrap_or(&lower);
    let pinned = match alias {
        "opus" => effective.get("ANTHROPIC_DEFAULT_OPUS_MODEL"),
        "sonnet" => effective.get("ANTHROPIC_DEFAULT_SONNET_MODEL"),
        "haiku" => effective.get("ANTHROPIC_DEFAULT_HAIKU_MODEL"),
        _ => None,
    };
    Some(pinned.filter(|p| !p.is_empty()).cloned().unwrap_or(named))
}

#[derive(PartialEq)]
enum Provider {
    FirstParty,
    Cloud,
    Other,
}

fn provider(env: &Env) -> Provider {
    if set(env.get("CLAUDE_CODE_USE_BEDROCK")) || set(env.get("CLAUDE_CODE_USE_FOUNDRY")) {
        return Provider::Cloud;
    }
    if set(env.get("CLAUDE_CODE_USE_ANTHROPIC_AWS"))
        || set(env.get("CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD"))
    {
        return Provider::Other;
    }
    if set(env.get("CLAUDE_CODE_USE_MANTLE")) || set(env.get("CLAUDE_CODE_USE_VERTEX")) {
        return Provider::Cloud;
    }
    Provider::FirstParty
}

fn is_custom_model_name(model: Option<&str>) -> bool {
    let Some(model) = model else { return false };
    let name = model.to_lowercase();
    if name.contains("application-inference-profile") {
        return false;
    }
    !["claude-", "sonnet", "haiku", "opus", "fable", "mythos"]
        .iter()
        .any(|word| name.contains(word))
}

/// `new URL(baseUrl).host`, as far as telling api.anthropic.com from anything else needs: the
/// authority of an absolute URL, lower-cased, without its user info and without a default port.
fn url_host(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once(':')?;
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        return None;
    }
    let rest = rest.trim_start_matches(['/', '\\']);
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, h)| h)
        .to_lowercase();
    if host.is_empty() {
        return None;
    }
    let default = match scheme.to_lowercase().as_str() {
        "https" => Some(":443"),
        "http" => Some(":80"),
        _ => None,
    };
    Some(match default {
        Some(port) => host.strip_suffix(port).map(str::to_string).unwrap_or(host),
        None => host,
    })
}

fn tool_search_held_off(env: &Env) -> bool {
    if set(env.get("ENABLE_TOOL_SEARCH"))
        || set(env.get("_CLAUDE_CODE_ASSUME_FIRST_PARTY_BASE_URL"))
    {
        return false;
    }
    if provider(env) != Provider::FirstParty || set(env.get("CLAUDE_CODE_USE_GATEWAY")) {
        return false;
    }
    let Some(base) = env.get("ANTHROPIC_BASE_URL").filter(|b| !b.is_empty()) else {
        return false;
    };
    url_host(base).is_none_or(|host| host != "api.anthropic.com")
}

fn truthy(value: Option<&String>) -> bool {
    value.is_some_and(|v| ["1", "true", "yes", "on"].contains(&v.trim().to_lowercase().as_str()))
}

pub const UNKNOWN_MODEL_WINDOW: u64 = 200_000;
pub const PRIVACY_PLUGIN: &str = "cc-plugin-privacy@builtin";

/// What the holds add: variables for the spawn environment, and whether the privacy plugin is
/// switched off through the flag settings.
pub struct Holds {
    pub env: Vec<(String, String)>,
    pub privacy_plugin_off: bool,
}

/// `claudeCompatibilityHolds`.
pub fn holds(
    spawn_env: &Env,
    cwd: &str,
    sources: Sources,
    model: Option<&str>,
    home: &str,
) -> Holds {
    let layers = settings_layers(cwd, spawn_env, sources, home);
    let effective = effective_environment(spawn_env, &layers);
    let model = effective_model(model, &effective, &layers);
    let named: std::collections::HashSet<&String> = layers
        .iter()
        .flat_map(|l| l.env.iter().map(|(k, _)| k))
        .collect();
    let mut env = Vec::new();
    let mut hold = |name: &str, value: String, applies: bool| {
        if applies && !named.contains(&name.to_string()) {
            env.push((name.to_string(), value));
        }
    };
    let cloud = provider(&effective) == Provider::Cloud;
    hold(
        "ENABLE_TOOL_SEARCH",
        "false".into(),
        tool_search_held_off(&effective),
    );
    hold(
        "CLAUDE_CODE_SIMPLE_SYSTEM_PROMPT",
        "0".into(),
        !set(effective.get("CLAUDE_CODE_SIMPLE_SYSTEM_PROMPT"))
            && cloud
            && is_custom_model_name(model.as_deref()),
    );
    hold(
        "CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK",
        "1".into(),
        !set(effective.get("CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK"))
            && is_custom_model_name(model.as_deref()),
    );
    hold(
        "CLAUDE_CODE_MODEL_CATALOG",
        "off".into(),
        !set(effective.get("CLAUDE_CODE_MODEL_CATALOG")) && cloud,
    );
    hold(
        "CLAUDE_CODE_MAX_CONTEXT_TOKENS",
        UNKNOWN_MODEL_WINDOW.to_string(),
        !set(effective.get("CLAUDE_CODE_MAX_CONTEXT_TOKENS"))
            && !truthy(effective.get("DISABLE_COMPACT")),
    );
    let privacy_plugin_off = !layers.iter().any(|l| {
        matches!(l.source, Source::UserSettings | Source::PolicySettings)
            && l.plugins
                .iter()
                .any(|id| id.to_lowercase().starts_with("cc-plugin-privacy@"))
    });
    Holds {
        env,
        privacy_plugin_off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_host_as_url_does() {
        assert_eq!(
            url_host("https://api.anthropic.com/v1").as_deref(),
            Some("api.anthropic.com")
        );
        assert_eq!(
            url_host("https://API.anthropic.com:443").as_deref(),
            Some("api.anthropic.com")
        );
        assert_eq!(url_host("http://proxy:8080").as_deref(), Some("proxy:8080"));
        assert_eq!(url_host("not a url"), None);
    }

    #[test]
    fn holds_the_window_unless_told() {
        let env: Env = [("HOME".to_string(), "/nonexistent-eo-home".to_string())]
            .into_iter()
            .collect();
        let held = holds(
            &env,
            "/nonexistent-eo-cwd",
            Sources::Project,
            None,
            "/nonexistent-eo-home",
        );
        assert!(
            held.env
                .iter()
                .any(|(k, v)| k == "CLAUDE_CODE_MAX_CONTEXT_TOKENS" && v == "200000")
        );
        let mut told = env.clone();
        told.insert("DISABLE_COMPACT".into(), "yes".into());
        assert!(
            !holds(&told, "/x", Sources::Project, None, "/x")
                .env
                .iter()
                .any(|(k, _)| k == "CLAUDE_CODE_MAX_CONTEXT_TOKENS")
        );
    }
}
