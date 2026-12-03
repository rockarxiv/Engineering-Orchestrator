//! W7d S4, what a dispatch prepares (rust/eo-core/src/core/providers) against what the TypeScript's
//! `agentAttachments/`, `mcp/serverSecrets.ts`, `policy/organisationSecrets.ts` and `engine.ts`
//! do, recorded function by function by `apps/desktop/src/main/shell/ported.dispatchPrep.test.ts`.
//!
//! Each case lays out its files under a scratch directory of its own, then makes each call
//! through the Rust: it must return or throw what the TypeScript did, ask the same questions in
//! the same order (the resolver, the admin host's lookup, lease and release), warn the same, and
//! leave **the same files, byte for byte** — the generated `.mcp.json` and skills, the secrets
//! (rust/CORE.md's invariant-11 risk row). Invariant 11 itself is in the `admin-delivery` case:
//! without `eo_admin` in `allowedTools` the host is not asked and no bearer is leased.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use eo_shell::core::providers::admin_delivery::{
    AdminHost, AdminLease, admin_delivery_for, admin_dispatch_for,
};
use eo_shell::core::providers::cli_tools::{self, ProbeOptions};
use eo_shell::core::providers::secrets::{self, SecretRead, SecretStore, SecretsAt};
use eo_shell::core::providers::{
    engine, fingerprint, plugin_directory, prompts, server_environment,
};
use eo_shell::core::store::{Outcome, Thrown};
use eo_shell::core::unported::{Table, Unported};
use serde_json::{Map, Value, json};

use super::common;
use super::memory::questions;

/// The recording's store: sealed text reversed; anything else cannot be read.
pub(super) struct Sealed {
    pub available: bool,
    pub backend: &'static str,
}

impl SecretStore for Sealed {
    fn is_encryption_available(&self) -> bool {
        self.available
    }
    fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, String> {
        Ok(format!("sealed:{}", plain.chars().rev().collect::<String>()).into_bytes())
    }
    fn decrypt_string(&self, encrypted: &[u8]) -> Result<String, String> {
        let text = String::from_utf8_lossy(encrypted);
        text.strip_prefix("sealed:")
            .map(|sealed| sealed.chars().rev().collect())
            .ok_or_else(|| {
                "Error while decrypting the ciphertext provided to safeStorage.decryptString."
                    .into()
            })
    }
    fn selected_storage_backend(&self) -> Option<String> {
        Some(self.backend.to_owned())
    }
}

pub(super) const STORE: Sealed = Sealed {
    available: true,
    backend: "gnome_libsecret",
};
const WEAK: Sealed = Sealed {
    available: true,
    backend: "basic_text",
};
const NONE: Sealed = Sealed {
    available: false,
    backend: "unknown",
};

fn store_named(label: &Value) -> &'static Sealed {
    match label.as_str() {
        Some("weak") => &WEAK,
        Some("none") => &NONE,
        _ => &STORE,
    }
}

/// The admin host the recording asked: `lookup`, then a `lease` per bearer and its `release`.
struct AskedHost(Rc<Table>);

impl AdminHost for AskedHost {
    fn url(&self) -> Option<String> {
        let endpoint = self.0.call("lookup", Vec::new()).ok()?;
        endpoint["url"].as_str().map(str::to_owned)
    }
    fn lease(&self, agent_id: Option<&str>, directory: Option<&str>) -> AdminLease {
        let leased = self
            .0
            .call("lease", vec![json!(agent_id), json!(directory)])
            .unwrap_or(Value::Null);
        let table = Rc::clone(&self.0);
        AdminLease::new(
            leased["token"].as_str().unwrap_or_default().to_owned(),
            Rc::new(move || {
                let _ = table.call("release", Vec::new());
            }),
        )
    }
}

/// A test's scratch directory, removed however the test ends.
pub(super) struct Scratch(pub PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn with_root(value: &Value, root: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace("<scratch>", root)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| with_root(item, root)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), with_root(item, root)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn scrubbed(value: &Value, root: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(root, "<scratch>")),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| scrubbed(item, root)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), scrubbed(item, root)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Every file under `root`, by its path, with its content.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(directory: &Path, prefix: &str, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                walk(&entry.path(), &path, out);
            } else if kind.is_file() {
                let bytes = std::fs::read(entry.path()).unwrap_or_default();
                out.insert(path, String::from_utf8_lossy(&bytes).into_owned());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, "", &mut out);
    out
}

pub(super) fn lay_out(root: &Path, setup: &Value) {
    for (path, file) in setup.as_object().into_iter().flatten() {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).expect("a setup directory");
        }
        std::fs::write(&target, file["content"].as_str().unwrap_or_default())
            .expect("a setup file");
        #[cfg(unix)]
        if file["executable"] == true {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
                .expect("executable");
        }
    }
}

fn text(args: &[Value], index: usize) -> String {
    match args.get(index) {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn object(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn strings(values: Vec<String>) -> Value {
    Value::Array(values.into_iter().map(Value::String).collect())
}

fn thrown(outcome: Outcome<Value>) -> Result<Value, String> {
    outcome.map_err(|Thrown(message)| message)
}

/// One recorded call, made through the Rust: what it returned (`undefined` as eo-js's marker), or
/// what it threw.
#[allow(clippy::too_many_lines)]
fn call(
    function: &str,
    args: &[Value],
    table: &Rc<Table>,
    root: &Path,
    runtime: &tokio::runtime::Runtime,
) -> Result<Value, String> {
    let unported: &dyn Unported = table.as_ref();
    let servers_dir = root.join("mcp-server-secrets");
    let organisation_dir = root.join("organisation-secrets");
    let servers = SecretsAt {
        directory: &servers_dir,
        store: &STORE,
    };
    let organisation = SecretsAt {
        directory: &organisation_dir,
        store: &STORE,
    };
    let delivery = |value: &Value| {
        value.as_object().map(
            |admin| eo_shell::core::providers::admin_delivery::AdminMcpDelivery {
                url: admin["url"].as_str().unwrap_or_default().to_owned(),
                env_name: admin["envName"].as_str().unwrap_or_default().to_owned(),
            },
        )
    };
    let host_of = |label: &Value| -> Option<AskedHost> {
        (label != "none").then(|| AskedHost(Rc::clone(table)))
    };
    let probe = |index: usize| ProbeOptions::from_json(args.get(index).unwrap_or(&Value::Null));
    let undefined = eo_js::undefined_value;
    let read_json = |read: Outcome<SecretRead>| read.map(|read| read.to_json());
    Ok(match function {
        // ── pluginDirectory.ts ──
        "qualifiedServerName" => json!(plugin_directory::qualified_server_name(&text(args, 0))),
        "qualifiedSkillName" => json!(plugin_directory::qualified_skill_name(&text(args, 0))),
        "isDeliverable" => json!(plugin_directory::is_deliverable(&args[0])),
        "deliverableAttachments" => plugin_directory::deliverable_attachments(&args[0]),
        "skillFiles" => plugin_directory::skill_files(&args[0])
            .iter()
            .map(plugin_directory::PluginFile::to_json)
            .collect(),
        "toolDirectoryFiles" => {
            plugin_directory::tool_directory_files(&args[0], delivery(&args[1]).as_ref())
                .iter()
                .map(plugin_directory::PluginFile::to_json)
                .collect()
        }
        "toolDirectoryPath" => json!(plugin_directory::tool_directory_path(
            &text(args, 0),
            &text(args, 1),
            &text(args, 2)
        )),
        "writeToolDirectory" => thrown(
            plugin_directory::write_tool_directory(
                &text(args, 0),
                &args[1],
                delivery(&args[2]).as_ref(),
            )
            .map(|written| written.map_or(Value::Null, |written| written.to_json())),
        )?,
        "toolDirectorySkillNames" => {
            strings(plugin_directory::tool_directory_skill_names(&text(args, 0)))
        }
        "toolDirectorySkills" => {
            Value::Array(plugin_directory::tool_directory_skills(&text(args, 0)))
        }
        "toolDirectorySkillsPromptSection" => json!(
            plugin_directory::tool_directory_skills_prompt_section(&text(args, 0))
        ),
        "readToolDirectoryServers" => Value::Object(
            plugin_directory::read_tool_directory_servers(&text(args, 0))
                .into_iter()
                .collect(),
        ),
        "toolDirectoryMcpConfigPath" => json!(plugin_directory::tool_directory_mcp_config_path(
            &text(args, 0)
        )),
        "toolDirectoryServerToolPrefixes" => strings(
            plugin_directory::tool_directory_server_tool_prefixes(&text(args, 0)),
        ),
        "writeAgentToolDirectory" => {
            let options = &args[0];
            thrown(
                plugin_directory::write_agent_tool_directory(
                    unported,
                    options["root"].as_str().unwrap_or_default(),
                    options["itemId"].as_str().unwrap_or_default(),
                    options["agentId"].as_str().unwrap_or_default(),
                    &options["scope"],
                    delivery(&options["admin"]).as_ref(),
                )
                .map(|written| written.map_or(Value::Null, |written| written.to_json())),
            )?
        }
        "releaseItemToolDirectories" => {
            plugin_directory::release_item_tool_directories(&text(args, 0), &text(args, 1));
            undefined()
        }
        // ── adminDelivery.ts ──
        "adminDeliveryFor" => {
            let host = host_of(&args[1]);
            admin_delivery_for(&args[0], host.as_ref().map(|host| host as &dyn AdminHost))
                .map_or(Value::Null, |delivery| delivery.to_json())
        }
        "adminDispatchFor" => {
            let host = host_of(&args[1]);
            let directory = args.get(2).and_then(Value::as_str);
            match admin_dispatch_for(
                &args[0],
                host.as_ref().map(|host| host as &dyn AdminHost),
                directory,
            ) {
                None => Value::Null,
                Some(dispatch) => {
                    // The recording let the bearer go where it went on to say what it got.
                    if args.len() > 2 {
                        dispatch.release();
                    }
                    json!({ "server": dispatch.server.to_json(), "environment": dispatch.environment_json() })
                }
            }
        }
        // ── serverSecrets.ts ──
        "mcpKeychainStatus" => secrets::mcp_keychain_status(store_named(&args[0])),
        "readMcpServerSecretEntry" => thrown(read_json(secrets::read_mcp_server_secret_entry(
            servers,
            &text(args, 0),
            &text(args, 1),
        )))?,
        "readMcpServerSecret" => thrown(
            secrets::read_mcp_server_secret(servers, &text(args, 0), &text(args, 1))
                .map(|read| json!(read)),
        )?,
        "listMcpServerSecretNames" => {
            thrown(secrets::list_mcp_server_secret_names(servers, &text(args, 0)).map(strings))?
        }
        "listMcpServerUnreadableNames" => {
            thrown(secrets::list_mcp_server_unreadable_names(servers, &text(args, 0)).map(strings))?
        }
        "storeMcpServerSecret" => {
            let at = SecretsAt {
                directory: &servers_dir,
                store: store_named(&args[0]),
            };
            thrown(
                secrets::store_mcp_server_secret(
                    at,
                    &text(args, 1),
                    &text(args, 2),
                    &text(args, 3),
                )
                .map(|stored| secrets::stored_json(&stored)),
            )?
        }
        "clearMcpServerSecret" => thrown(
            secrets::clear_mcp_server_secret(servers, &text(args, 0), &text(args, 1))
                .map(|()| undefined()),
        )?,
        "clearMcpServerSecrets" => thrown(
            secrets::clear_mcp_server_secrets(servers, &text(args, 0)).map(|()| undefined()),
        )?,
        // ── organisationSecrets.ts ──
        "readOrganisationSecretEntry" => thrown(read_json(
            secrets::read_organisation_secret_entry(organisation, &text(args, 0)),
        ))?,
        "readOrganisationSecret" => thrown(
            secrets::read_organisation_secret(organisation, &text(args, 0)).map(|read| json!(read)),
        )?,
        "listOrganisationSecretNames" => {
            thrown(secrets::list_organisation_secret_names(organisation).map(strings))?
        }
        "organisationSecretValues" => {
            thrown(secrets::organisation_secret_values(organisation).map(Value::Object))?
        }
        "storeOrganisationSecret" => {
            let at = SecretsAt {
                directory: &organisation_dir,
                store: store_named(&args[0]),
            };
            thrown(
                secrets::store_organisation_secret(at, &text(args, 1), &text(args, 2))
                    .map(|stored| secrets::stored_json(&stored)),
            )?
        }
        "clearOrganisationSecret" => thrown(
            secrets::clear_organisation_secret(organisation, &text(args, 0)).map(|()| undefined()),
        )?,
        "replaceOrganisationSecrets" => thrown(secrets::replace_organisation_secrets(
            organisation,
            &object(&args[0]),
        ))?,
        "forgetOrganisationSecrets" => {
            secrets::forget_organisation_secrets(organisation);
            undefined()
        }
        // ── serverEnvironment.ts and engine.ts's reader ──
        "attachmentEnvironment" => {
            let read = |name: &str| secrets::read_organisation_secret_entry(organisation, name);
            let reader: Option<&server_environment::OrganisationReader<'_>> =
                (args[2] == true).then_some(&read as &server_environment::OrganisationReader<'_>);
            thrown(
                server_environment::attachment_environment(
                    unported,
                    &text(args, 0),
                    servers,
                    reader,
                    &object(&args[3]),
                )
                .map(|read| read.to_json()),
            )?
        }
        "codexServerSecretReader" => {
            let stores = engine::SecretStores {
                servers: (args[0] == true).then_some(servers),
                organisation: (args[1] == true).then_some(organisation),
            };
            thrown(
                engine::codex_server_secret(
                    stores,
                    &text(args, 2),
                    &text(args, 3),
                    &object(&args[4]),
                )
                .map(|read| engine::server_secret_json(&read)),
            )?
        }
        // ── fingerprint.ts ──
        "canonicalAttachments" => json!(fingerprint::canonical_attachments(
            &args[0],
            args[1] == true
        )),
        "fingerprintAttachments" => json!(fingerprint::fingerprint_attachments(
            &args[0],
            args[1] == true
        )),
        "fingerprintToolSurface" => json!(fingerprint::fingerprint_tool_surface(&args[0])),
        "EMPTY_ATTACHMENTS_HASH" => json!(fingerprint::empty_attachments_hash()),
        "EMPTY_TOOL_SURFACE_HASH" => json!(fingerprint::empty_tool_surface_hash()),
        "toolSurfaceVerdict" => json!(fingerprint::tool_surface_verdict(
            args[0].as_str(),
            &args[1]
        )),
        "agentAttachmentsHash" => thrown(
            fingerprint::agent_attachments_hash(unported, &text(args, 0), &args[1])
                .map(Value::String),
        )?,
        "agentSurfaceKey" => {
            thrown(fingerprint::agent_surface_key(unported, &text(args, 0)).map(Value::String))?
        }
        "agentToolSurfaceVerdict" => thrown(
            fingerprint::agent_tool_surface_verdict(
                unported,
                args[0].as_str(),
                &text(args, 1),
                &args[2],
            )
            .map(|verdict| json!(verdict)),
        )?,
        "agentToolSurfaceHash" => thrown(
            fingerprint::agent_tool_surface_hash(unported, &text(args, 0), &args[1])
                .map(Value::String),
        )?,
        "providerCacheKey" => {
            let identity = &args[1];
            let given = |key: &str| identity[key].as_str().map(str::to_owned);
            let identity = engine::ProviderIdentity {
                eo_mcp_server_path: given("eoMcpServerPath").unwrap_or_default(),
                db_path: given("dbPath"),
                runtime_root: given("runtimeRoot").unwrap_or_default(),
                executable_path: given("executablePath"),
                sdk_entry_path: given("sdkEntryPath"),
                api_key_directory: given("apiKeyDirectory"),
                demo_provider_delay_ms: identity["demoProviderDelayMs"].as_f64(),
                codex_home_roots: identity["codexHomeRoots"].as_array().map(|roots| {
                    roots
                        .iter()
                        .filter_map(|root| root.as_str().map(str::to_owned))
                        .collect()
                }),
            };
            thrown(engine::provider_cache_key(&args[0], unported, &identity).map(Value::String))?
        }
        // ── cliTools.ts ──
        "agentSpawnSearchDirectories" => strings(cli_tools::agent_spawn_search_directories(
            &object(&args[0]),
            &text(args, 1),
        )),
        "resolveCliToolPath" => json!(cli_tools::resolve_cli_tool_path(&text(args, 0), &probe(1))),
        "detectCliTool" => cli_tools::detect_cli_tool(&text(args, 0), &probe(1)),
        "helpInvocation" => cli_tools::help_invocation(&text(args, 0), &probe(1)).to_json(),
        "describeFromHelp" => json!(cli_tools::describe_from_help(&text(args, 0))),
        "draftCliToolDescription" => runtime.block_on(cli_tools::draft_cli_tool_description(
            &text(args, 0),
            &probe(1),
        )),
        // ── skillsPrompt.ts and cliToolsPrompt.ts ──
        "oneLine" => json!(prompts::one_line(&text(args, 0))),
        "skillsPromptSection" => json!(prompts::skills_prompt_section(&args[0], &text(args, 1))),
        "withSkillsSection" => json!(prompts::with_skills_section(&text(args, 0), &text(args, 1))),
        "cliToolsPromptSection" => json!(prompts::cli_tools_prompt_section(&args[0])),
        "openingPrompt" => json!(prompts::opening_prompt(
            &text(args, 0),
            &text(args, 1),
            Some(&args[2]).filter(|tools| !tools.is_null())
        )),
        "missingCliToolNotice" => json!(prompts::missing_cli_tool_notice(&args[0], &text(args, 1))),
        // A person's own edit, between two calls.
        "writeFile" => {
            std::fs::write(text(args, 0), text(args, 1)).expect("the edit");
            undefined()
        }
        // ── codexHome.ts ──
        "codexHomeRefusal" => json!(engine::codex_home_refusal(
            &args[0],
            &text(args, 1),
            &text(args, 2)
        )),
        "agentsWithCodexHomes" => json!({ "$set": engine::agents_with_codex_homes(&args[0]) }),
        other => panic!("the recording calls {other}, which this replay does not make"),
    })
}

#[test]
fn what_a_dispatch_prepares_is_what_the_typescript_prepared() {
    let recorded = common::fixture("ported-dispatch-prep.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() >= 8, "a recording of {} cases", cases.len());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let scratch =
        Scratch(std::env::temp_dir().join(format!("eo-dispatch-prep-rs-{}", std::process::id())));
    let calls = Cell::new(0_usize);
    let mut functions = std::collections::BTreeSet::new();
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let root = scratch.0.join(name);
        std::fs::create_dir_all(&root).expect("the case's directory");
        lay_out(&root, &case["setup"]);
        let root_text = root.to_string_lossy().into_owned();
        for recorded in case["calls"].as_array().expect("calls") {
            let function = recorded["fn"].as_str().expect("fn");
            functions.insert(function.to_owned());
            calls.set(calls.get() + 1);
            let args = with_root(&recorded["args"], &root_text);
            let args = args.as_array().cloned().unwrap_or_default();
            let table = Rc::new(Table::new(
                recorded["asked"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            ));
            let made = call(function, &args, &table, &root, &runtime);
            let mut out = Map::new();
            match made {
                Ok(value) if eo_js::Js::of(&value).is_undefined() => {
                    out.insert("undefined".into(), json!(true));
                }
                Ok(value) => {
                    out.insert("returned".into(), scrubbed(&value, &root_text));
                }
                Err(message) => {
                    out.insert("threw".into(), json!(message));
                }
            }
            let mut expected = Map::new();
            for key in ["returned", "undefined", "threw"] {
                if let Some(value) = recorded.get(key) {
                    expected.insert(key.into(), value.clone());
                }
            }
            assert_eq!(
                Value::Object(out),
                Value::Object(expected),
                "{name}: {function}({})",
                recorded["args"]
            );
            assert_eq!(
                questions(&Value::Array(table.asked())),
                questions(&scrubbed(&recorded["asked"], &root_text)),
                "{name}: {function} asked"
            );
            let files: BTreeMap<String, String> = tree(&root)
                .into_iter()
                .map(|(path, content)| (path, content.replace(&root_text, "<scratch>")))
                .collect();
            let wanted: BTreeMap<String, String> = recorded["tree"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(path, content)| {
                    (
                        path.clone(),
                        content.as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect();
            assert_eq!(files, wanted, "{name}: the files after {function}");
        }
    }
    assert!(calls.get() > 150, "{} calls", calls.get());
    assert!(functions.len() > 60, "{} functions", functions.len());
}

#[test]
fn the_admin_server_reaches_only_an_agent_whose_allowed_tools_name_it() {
    // Invariant 11, beside the recording: every grant spelling against every other agent shape.
    struct Counting(Cell<usize>);
    impl AdminHost for Counting {
        fn url(&self) -> Option<String> {
            Some("http://127.0.0.1:1/mcp".into())
        }
        fn lease(&self, _: Option<&str>, _: Option<&str>) -> AdminLease {
            self.0.set(self.0.get() + 1);
            AdminLease::new("t".into(), Rc::new(|| {}))
        }
    }
    let host = Counting(Cell::new(0));
    for (config, granted) in [
        (json!({ "allowedTools": ["eo_admin"] }), true),
        (json!({ "allowedTools": ["eo_admin__pipeline_save"] }), true),
        (json!({ "allowedTools": ["mcp__eo_admin"] }), true),
        (
            json!({ "allowedTools": ["mcp__eo_admin__pipeline_save"] }),
            true,
        ),
        (
            json!({ "allowedTools": ["mcp__eo__comment", "Read"] }),
            false,
        ),
        (json!({ "allowedTools": ["eo_administrator"] }), false),
        (json!({}), false),
        (json!({ "allowedTools": "eo_admin" }), false),
    ] {
        let agent = json!({ "id": "a", "config": config });
        let before = host.0.get();
        let dispatch = admin_dispatch_for(&agent, Some(&host), None);
        assert_eq!(dispatch.is_some(), granted, "{config}");
        assert_eq!(
            admin_delivery_for(&agent, Some(&host)).is_some(),
            granted,
            "{config}"
        );
        assert_eq!(
            host.0.get() - before,
            usize::from(granted),
            "a bearer leased for {config}"
        );
    }
}
