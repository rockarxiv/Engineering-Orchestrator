//! `repositoryIntelligence/gate.ts` (EO-148): whether EO builds and serves repository
//! intelligence at all, and which implementation does it. Two keys in `app_settings`, read at
//! call time and never cached, merged per key against the defaults; and the switch as one string,
//! for the provider cache's key.

use eo_core::core::repo::settings::{get_setting, set_setting};
use eo_core::core::store::{Outcome, Store};
use serde_json::{Value, json};

/// `REPOSITORY_INTELLIGENCE_ENABLED_KEY`.
pub const ENABLED_KEY: &str = "repositoryIntelligence.enabled";
/// `REPOSITORY_INTELLIGENCE_PROVIDER_KEY`.
pub const PROVIDER_KEY: &str = "repositoryIntelligence.provider";
/// `DEFAULT_REPOSITORY_INTELLIGENCE_PROVIDER`.
pub const DEFAULT_PROVIDER: &str = "codewiki";

/// `RepositoryIntelligenceConfig`, as `getSetting` hands it back: whatever the row holds, which a
/// build that wrote something else may have made other than a boolean and a string.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub enabled: Value,
    pub provider: Value,
}

impl Config {
    /// `config.enabled`, as JavaScript tests it.
    pub fn enabled(&self) -> bool {
        eo_js::Js::of(&self.enabled).truthy()
    }

    /// The configuration as the channels answer it.
    pub fn to_value(&self) -> Value {
        json!({ "enabled": self.enabled, "provider": self.provider })
    }
}

/// `readRepositoryIntelligenceConfig(db)`.
pub fn read(connection: &rusqlite::Connection) -> rusqlite::Result<Config> {
    Ok(Config {
        enabled: get_setting(connection, ENABLED_KEY, &Value::Bool(false))?,
        provider: get_setting(connection, PROVIDER_KEY, &json!(DEFAULT_PROVIDER))?,
    })
}

/// [`read`] on the store.
pub fn read_on(store: &Store) -> Outcome<Config> {
    store.read(read)
}

/// `writeRepositoryIntelligenceConfig(db, patch)`: each field given written under its own key,
/// and the whole configuration answered.
pub fn write(store: &Store, enabled: Option<bool>, provider: Option<&str>) -> Outcome<Config> {
    if let Some(enabled) = enabled {
        set_setting(store, ENABLED_KEY, &Value::Bool(enabled))?;
    }
    if let Some(provider) = provider {
        set_setting(store, PROVIDER_KEY, &json!(provider))?;
    }
    read_on(store)
}

/// `repositoryIntelligenceFingerprint(config)`: both fields, always, including the provider while
/// the feature is off.
pub fn fingerprint(config: &Config) -> String {
    format!(
        "{}/{}",
        if config.enabled() { "on" } else { "off" },
        eo_js::Js::of(&config.provider).to_js_string()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fingerprint_names_both_fields() {
        let config = |enabled: Value, provider: Value| Config { enabled, provider };
        assert_eq!(
            fingerprint(&config(json!(false), json!("codewiki"))),
            "off/codewiki"
        );
        assert_eq!(
            fingerprint(&config(json!(true), json!("other"))),
            "on/other"
        );
        assert_eq!(fingerprint(&config(json!(1), json!(7))), "on/7");
        assert_eq!(fingerprint(&config(json!(""), json!(null))), "off/null");
    }
}
