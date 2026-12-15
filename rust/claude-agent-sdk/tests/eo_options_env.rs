//! `env`: the TS SDK's semantics. `None` inherits this process's environment; `Some(map)`
//! replaces it. Then `CLAUDE_CODE_ENTRYPOINT` and `CLAUDE_AGENT_SDK_VERSION` only if absent,
//! file checkpointing, `NODE_OPTIONS` removed, `DEBUG` from `DEBUG_CLAUDE_AGENT_SDK`.
//! Builds spawn options only: no CLI is started, and this process's environment is not changed.

use claude_agent_sdk_rs::ClaudeAgentOptions;
use std::collections::HashMap;

fn env_of(env: Option<HashMap<String, String>>) -> HashMap<String, String> {
    let mut o = ClaudeAgentOptions::builder()
        .cli_path("/opt/eo/claude")
        .build();
    o.env = env;
    o.to_spawn_options().unwrap().env
}

fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn given_env_replaces_the_inherited_environment() {
    let env = env_of(Some(map(&[("ANTHROPIC_API_KEY", "k"), ("HOME", "/h")])));
    assert_eq!(
        env,
        map(&[
            ("ANTHROPIC_API_KEY", "k"),
            ("HOME", "/h"),
            ("CLAUDE_CODE_ENTRYPOINT", "sdk-rs"),
            ("CLAUDE_AGENT_SDK_VERSION", env!("CARGO_PKG_VERSION")),
        ])
    );
    // Nothing of this process's environment leaks in (PATH is set for any test run).
    assert!(std::env::var_os("PATH").is_some());
    assert!(!env.contains_key("PATH"));
}

#[test]
fn empty_env_is_an_empty_environment_not_inheritance() {
    let env = env_of(Some(HashMap::new()));
    assert_eq!(env.len(), 2, "{env:?}");
}

#[test]
fn no_env_inherits_this_process() {
    let env = env_of(None);
    for (k, v) in std::env::vars() {
        if matches!(k.as_str(), "NODE_OPTIONS" | "DEBUG") {
            continue;
        }
        assert_eq!(env.get(&k), Some(&v), "{k} not inherited");
    }
}

#[test]
fn entrypoint_and_version_are_kept_when_given() {
    let env = env_of(Some(map(&[
        ("CLAUDE_CODE_ENTRYPOINT", "eo"),
        ("CLAUDE_AGENT_SDK_VERSION", "0.3.329"),
    ])));
    assert_eq!(env["CLAUDE_CODE_ENTRYPOINT"], "eo");
    assert_eq!(env["CLAUDE_AGENT_SDK_VERSION"], "0.3.329");
}

#[test]
fn file_checkpointing_sets_its_variable() {
    let mut o = ClaudeAgentOptions::builder()
        .cli_path("/opt/eo/claude")
        .enable_file_checkpointing(true)
        .build();
    o.env = Some(HashMap::new());
    let env = o.to_spawn_options().unwrap().env;
    assert_eq!(env["CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING"], "true");
}

#[test]
fn node_options_is_removed() {
    let env = env_of(Some(map(&[("NODE_OPTIONS", "--inspect"), ("KEEP", "1")])));
    assert!(!env.contains_key("NODE_OPTIONS"));
    assert_eq!(env["KEEP"], "1");
}

#[test]
fn debug_follows_debug_claude_agent_sdk() {
    let env = env_of(Some(map(&[("DEBUG", "app:*")])));
    assert!(
        !env.contains_key("DEBUG"),
        "DEBUG removed without the SDK flag"
    );
    for on in ["1", "true", "YES", "on"] {
        let env = env_of(Some(map(&[("DEBUG_CLAUDE_AGENT_SDK", on)])));
        assert_eq!(env["DEBUG"], "1", "{on}");
    }
    let env = env_of(Some(map(&[
        ("DEBUG_CLAUDE_AGENT_SDK", "0"),
        ("DEBUG", "x"),
    ])));
    assert!(!env.contains_key("DEBUG"));
}

#[test]
fn eo_turn_env_is_exactly_what_eo_gives_plus_the_sdk_defaults() {
    // claude.ts: `options.env = { ...process.env, ANTHROPIC_API_KEY, CLAUDE_CODE_DISABLE_AUTO_MEMORY: "1" }`
    let mut given: HashMap<String, String> = std::env::vars().collect();
    given.remove("NODE_OPTIONS");
    given.remove("DEBUG");
    given.remove("DEBUG_CLAUDE_AGENT_SDK");
    given.insert("ANTHROPIC_API_KEY".into(), "sk-test".into());
    given.insert("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), "1".into());
    let env = env_of(Some(given.clone()));
    let mut expected = given;
    expected
        .entry("CLAUDE_CODE_ENTRYPOINT".into())
        .or_insert_with(|| "sdk-rs".into());
    expected
        .entry("CLAUDE_AGENT_SDK_VERSION".into())
        .or_insert_with(|| env!("CARGO_PKG_VERSION").into());
    assert_eq!(env, expected);
}
