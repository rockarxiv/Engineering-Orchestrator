//! MCP servers and connectors, answered in Rust on the backend's secret files (the formats
//! `src/ported/secrets.rs` ports) and the connectors fold the packs install
//! (`super::registry::connectors`), as `src/ported/PORTING.md` describes.
//!
//! Ported, each whole, from `ipc/mcpServerCommands.ts`, `ipc/connectorCommands.ts`,
//! `connectors/list.ts`, `mcp/serverSecrets.ts` and `db/repos/mcpServersRepo.ts`:
//!
//! - `mcpServers:list` — `listMcpServerViews`: every row of `mcp_servers` by name (`toServer`,
//!   archived ones only when asked for), each with the declared names whose value decrypts
//!   (`secretsSet`) and those stored that do not (`secretsUnreadable`), read from
//!   `<userData>/mcp-server-secrets/<id>`; the keychain's status (`mcpKeychainStatus`); the
//!   organisation's published ids and the servers it publishes this machine has not installed
//!   (`readPolicy`, parsed as `OrganisationPolicySchema` parses it, an unreadable policy read as
//!   none); the organisation's secret names (`<userData>/organisation-secrets`, the ones that
//!   decrypt); and the shared environment variables a run is given
//!   (`agentRunVariables(…, null)` over `<userData>/module-secrets`, less the names EO keeps).
//! - `connectors:list` — `listConnectorsCommand` over `listConnectorViews`: the packs' connectors
//!   (`packConnectors()`) and every live row carrying one, narrowed for a role to the servers
//!   attached to a dispatchable agent staffing it (`getAgentAttachments`), in `localeCompare`
//!   order of their labels.
//! - `mcpServers:save` — `saveMcpServerCommand`: the organisation's refusal for a published row
//!   (`isManagedServer`), then `saveMcpServer` (`readMcpServerDraft`, the uniqueness of the name,
//!   what an edit leaves out kept, the connector's names folded into `env_names`).
//! - `mcpServers:setEnabled` and `mcpServers:archive` — `setMcpServerEnabledCommand` and
//!   `archiveMcpServerCommand` (the latter refused for a published row).
//! - `connectors:connectToken` — `connectConnectorTokenCommand`: the values written in the order
//!   the setup declares them, all or none, a refused second write putting the first back as it
//!   found it (`rollBack`).
//! - `connectors:disconnect` — `disconnectConnectorCommand`: the setup's own names cleared.
//!
//! Each write is announced as `announcePipeline` announces it: `config:changed` whenever the
//! handler answered, refusals included, and not when it threw.
//!
//! **The keychain** is the one the shell found and sends the backend in `hello`
//! ([`Secrets::keychain`]): `mcpKeychainStatus` reads `isEncryptionAvailable()` and
//! `getSelectedStorageBackend()`, which `platform/shell.ts` answers from exactly `available` and
//! `backend`, and the values are encrypted and decrypted with the same keys ([`OsCrypt`]).
//!
//! **Whether this desktop is the record** (`isTheRecord` in `handlers.ts`, which decides whether
//! a published row is protected: `policyProtectingCopies`) is the backend's memory: whether a
//! managed client is signed in, `resources.managed.client() !== null`. `startMain` builds the
//! device record over the same `managed.client()` (`transport`), and `isReplica(db)` asked with no
//! item is `remote.linked()`, which is `transport() !== null`; so `isTheRecord()` is
//! `!isReplica(db)`, which is asked of the backend ([`Writer::ask`]). It is not a constant on the
//! desktop: a solo desktop is its own record, and a signed-in one is not.
//!
//! **What the response schema refuses.** A row the TypeScript lists is parsed by
//! `McpServerViewSchema` on its way out, and a row it cannot read fails the whole answer
//! (`Error: Handler for "…" returned a response that fails its own schema`, the unpackaged
//! backend's words) — a declared server with no command among them. That check is reproduced
//! here, all but one part of it: `z.url()`, which is WHATWG's URL parser (`URL.canParse`). This
//! answers it where it can be sure ([`url_parses`]: no scheme; an `http`, `https`, `ws`, `wss`
//! or `ftp` URL with a plain host and a port it can read; any other scheme without an
//! authority), and hands the request back to the backend unchanged where it cannot (an
//! internationalised host, a userinfo, an IPv6 literal, …) — before anything is written, so the
//! backend's answer is the whole answer. A published policy carrying a remote server whose URL
//! this cannot vouch for is handed back the same way wherever it would decide the answer. So is
//! a row a hand-edited database left with a BLOB or a non-finite number where drizzle reads
//! text or a number, and a connector declaring a secret named for an `Object.prototype` property
//! that a token write would reach (`input.values[name]` is then inherited).
//!
//! What the TypeScript throws with a message of its own words — a server id or a name that
//! cannot be a path, `Error: refusing to build a secret path from "…"` — is answered as the
//! unpackaged backend answers it, `String(error)`. What it throws in V8's or Node's words (JSON
//! that does not parse, a file system error the store does not catch) is `Internal error`, as a
//! packaged backend says it.
//!
//! Nothing here answers a value: names only, as the TypeScript (invariant 11 is unchanged — these
//! are the person's channels, and `connectors:*` are not offered to any agent).
//!
//! Left with the backend:
//!
//! - `connectors:connectOAuth` opens the person's browser (`platform.openExternal`) and waits on a
//!   loopback callback and the provider's token endpoint (`runConnectorOAuth`): a browser and the
//!   network.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use super::secrets::{OsCrypt, Secrets};
use super::store::Store;
use super::write::Writer;
use super::{js, js_trim, registry};
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 7] = [
    "mcpServers:list",
    "connectors:list",
    "mcpServers:save",
    "mcpServers:setEnabled",
    "mcpServers:archive",
    "connectors:connectToken",
    "connectors:disconnect",
];

/// The channels `announcePipeline` wraps.
const ANNOUNCED: [&str; 5] = [
    "mcpServers:save",
    "mcpServers:setEnabled",
    "mcpServers:archive",
    "connectors:connectToken",
    "connectors:disconnect",
];

pub fn register(
    router: Router,
    store: Arc<Store>,
    writer: Arc<Writer>,
    secrets: Arc<Secrets>,
) -> Router {
    let context = Arc::new(Context {
        store,
        writer,
        secrets,
    });
    let mut router = router;
    for channel in CHANNELS {
        let context = Arc::clone(&context);
        router = router.with(channel, move |request: Request| -> Answer {
            let context = Arc::clone(&context);
            Box::pin(async move { context.answer(request).await })
        });
    }
    router
}

// ── The handlers ───────────────────────────────────────────────────

struct Context {
    store: Arc<Store>,
    writer: Arc<Writer>,
    secrets: Arc<Secrets>,
}

/// What a handler answered.
enum Reply {
    /// The answer, as the response schema leaves it.
    Data(Value),
    /// An answer the response schema refuses.
    Unfit,
    /// One this cannot vouch for: the backend answers it, unchanged.
    Back,
}

/// Why a handler did not answer.
enum Fault {
    /// What the TypeScript throws, as `String(error)` says it.
    Thrown(String),
    /// What it throws in words this does not reproduce.
    Internal(String),
    /// What only the backend can say: decided before anything is written.
    Back,
}

type Handled = Result<Reply, Fault>;

fn internal(error: impl std::fmt::Display) -> Fault {
    Fault::Internal(error.to_string())
}

impl Context {
    async fn answer(&self, request: Request) -> Value {
        let channel = request.channel.clone();
        let payload = request.payload.clone();
        let payload = payload.as_ref();
        let handled = match channel.as_str() {
            "mcpServers:list" => match check_list(payload) {
                Ok(include) => Ok(self.list_servers(include)),
                Err(issues) => Err(issues),
            },
            "connectors:list" => match check_role(payload) {
                Ok(role) => Ok(self.list_connectors(role.as_deref())),
                Err(issues) => Err(issues),
            },
            "mcpServers:save" => match check_draft(payload) {
                Ok(draft) => Ok(self.save(draft).await),
                Err(issues) => Err(issues),
            },
            "mcpServers:setEnabled" => match check_enabled(payload) {
                Ok((id, enabled)) => Ok(self.set_enabled(&id, enabled)),
                Err(issues) => Err(issues),
            },
            "mcpServers:archive" => match check_id(payload, "id") {
                Ok(id) => Ok(self.archive(&id).await),
                Err(issues) => Err(issues),
            },
            "connectors:connectToken" => match check_token(payload) {
                Ok((server, values)) => Ok(self.connect_token(&server, &values)),
                Err(issues) => Err(issues),
            },
            "connectors:disconnect" => match check_id(payload, "serverId") {
                Ok(server) => Ok(self.disconnect(&server)),
                Err(issues) => Err(issues),
            },
            other => Err(vec![format!("{other} is not a connectors channel")]),
        };
        let handled = match handled {
            Err(issues) => return super::refused(&channel, issues),
            Ok(handled) => handled,
        };
        if matches!(handled, Ok(Reply::Back) | Err(Fault::Back)) {
            return self.writer.forward(request).await;
        }
        if handled.is_ok() && ANNOUNCED.contains(&channel.as_str()) {
            self.writer.push("config:changed", json!({}));
        }
        match handled {
            Ok(Reply::Data(data)) => super::ok(data),
            Ok(Reply::Unfit) => json!({
                "ok": false,
                "error": {
                    "message": format!(
                        "Error: Handler for \"{channel}\" returned a response that fails its own schema"
                    )
                }
            }),
            Err(Fault::Thrown(message)) => json!({ "ok": false, "error": { "message": message } }),
            Err(Fault::Internal(detail)) => {
                eprintln!("[eo-shell] {channel} failed: {detail}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
            // Handed back above.
            Ok(Reply::Back) | Err(Fault::Back) => {
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        }
    }

    fn crypt(&self) -> OsCrypt {
        OsCrypt::from_keychain(&self.secrets.keychain)
    }

    fn servers(&self) -> ServerSecrets {
        ServerSecrets {
            directory: self.secrets.user_data.join("mcp-server-secrets"),
            crypt: self.crypt(),
            backend: self.secrets.keychain.backend.clone(),
        }
    }

    /// `mcpKeychainStatus(platform.keychain)`, from the facts `hello` carried.
    fn keychain(&self) -> Value {
        keychain_status(
            &self.secrets.keychain.backend,
            self.secrets.keychain.available,
        )
        .value()
    }

    /// Whether this process is the record (`isTheRecord()`): not while a client is signed in,
    /// which the backend answers as `isReplica` asked of no item.
    async fn is_the_record(&self) -> Result<bool, Fault> {
        match self
            .writer
            .ask("isReplica", json!({ "itemId": null }))
            .await
        {
            Ok(Value::Bool(replica)) => Ok(!replica),
            Ok(other) => Err(Fault::Internal(format!("isReplica answered {other}"))),
            Err(error) => Err(Fault::Internal(error)),
        }
    }

    // `listMcpServerViews`.
    fn list_servers(&self, include_archived: bool) -> Handled {
        let (policy, rows) = self
            .store
            .read(|connection| {
                Ok(read_policy(connection)
                    .and_then(|policy| Ok((policy, all_servers(connection)?))))
            })
            .map_err(internal)??;
        let servers = self.servers();
        let mut views = Vec::new();
        for server in rows
            .iter()
            .filter(|server| include_archived || server.archived_at.is_null())
        {
            views.push(server_view(&servers, server));
        }
        let keychain = self.keychain();
        let organisation = self.organisation_names()?;
        let variables = self.shared_variable_names();
        let published = match policy {
            Policy::Unknown(_) => return Ok(Reply::Back),
            Policy::Servers(published) => published,
        };
        let here: HashSet<&str> = rows.iter().map(|server| server.id_text.as_str()).collect();
        let unavailable: Vec<Value> = published
            .iter()
            .filter(|(id, _)| !here.contains(id.as_str()))
            .map(|(_, name)| json!({ "name": name, "problem": unavailable_server_problem(name) }))
            .collect();
        let mut listed = Vec::new();
        for view in views {
            match view {
                Fit::Fits(view) => listed.push(view),
                Fit::Unfit => return Ok(Reply::Unfit),
                Fit::Unknown => return Ok(Reply::Back),
            }
        }
        Ok(Reply::Data(json!({
            "servers": listed,
            "keychain": keychain,
            "managedIds": published.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
            "organisationSecrets": organisation,
            "environmentVariables": variables,
            "unavailable": unavailable,
        })))
    }

    // `listConnectorsCommand`.
    fn list_connectors(&self, role: Option<&str>) -> Handled {
        let (rows, reachable) = self
            .store
            .read(|connection| {
                Ok(all_servers(connection).and_then(|rows| {
                    let reachable = match role {
                        None => None,
                        Some(role) => Some(reachable_server_ids(connection, role, &rows)?),
                    };
                    Ok((rows, reachable))
                }))
            })
            .map_err(internal)??;
        let servers = self.servers();
        let live: Vec<&Server> = rows
            .iter()
            .filter(|server| server.archived_at.is_null())
            .collect();
        let mut views: Vec<(String, Option<Value>)> = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        for connector in registry::connectors() {
            seen.push(connector.server_name);
            // `reservedMcpServerName(serverName) === null`: the port answers `null` for
            // `constructor` too, and `{}` for `__proto__`.
            let row = if reserved_name(connector.server_name).is_none()
                && inherited_name(connector.server_name) != Some("[object Object]")
            {
                // `byName`: a later row of the same name would win, and names are unique.
                live.iter()
                    .rev()
                    .find(|server| server.name.as_str() == Some(connector.server_name))
                    .copied()
            } else {
                None
            };
            let setup = registry::pack_connector_setup(connector);
            views.push(connector_view(
                &servers,
                connector.server_name,
                &setup,
                row,
            )?);
        }
        for server in &live {
            let Some(setup) = &server.connector else {
                continue;
            };
            let Some(name) = server.name.as_str() else {
                return Err(Fault::Back);
            };
            if seen.contains(&name) {
                continue;
            }
            if let Some(reachable) = &reachable
                && !reachable.contains(&server.id_text)
            {
                continue;
            }
            views.push(connector_view(&servers, name, setup, Some(server))?);
        }
        views.sort_by(|(a, _), (b, _)| collate(a, b));
        let mut connectors = Vec::new();
        for (_, view) in views {
            match view {
                Some(view) => connectors.push(view),
                None => return Ok(Reply::Unfit),
            }
        }
        Ok(Reply::Data(
            json!({ "connectors": connectors, "keychain": self.keychain() }),
        ))
    }

    // `saveMcpServerCommand`, with `policyProtectingCopies(db, isTheRecord())`.
    async fn save(&self, draft: Draft) -> Handled {
        let the_record = self.is_the_record().await?;
        let now = self.writer.now();
        let servers = self.servers();
        self.writer
            .write(|transaction| {
                Ok(save_server(
                    transaction,
                    &servers,
                    &draft,
                    the_record,
                    now,
                    &|| self.writer.new_id(),
                ))
            })
            .map_err(internal)?
    }

    // `setMcpServerEnabledCommand`.
    fn set_enabled(&self, id: &str, enabled: bool) -> Handled {
        let now = self.writer.now();
        let servers = self.servers();
        self.writer
            .write(|transaction| {
                Ok((|| {
                    let Some(mut server) = get_server(transaction, id)? else {
                        return Ok(Reply::Data(
                            json!({ "server": null, "problem": "That MCP server no longer exists." }),
                        ));
                    };
                    server.enabled = enabled;
                    server.updated_at = json!(now);
                    let view = server_view(&servers, &server);
                    if matches!(view, Fit::Unknown) {
                        return Ok(Reply::Back);
                    }
                    transaction
                        .execute(
                            "UPDATE mcp_servers SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
                            (i64::from(enabled), now, id),
                        )
                        .map_err(internal)?;
                    Ok(match view {
                        Fit::Fits(view) => Reply::Data(json!({ "server": view, "problem": null })),
                        _ => Reply::Unfit,
                    })
                })())
            })
            .map_err(internal)?
    }

    // `archiveMcpServerCommand`, with `policyProtectingCopies(db, isTheRecord())`.
    async fn archive(&self, id: &str) -> Handled {
        let the_record = self.is_the_record().await?;
        let now = self.writer.now();
        self.writer
            .write(|transaction| {
                Ok((|| {
                    if !the_record {
                        match read_policy(transaction)? {
                            Policy::Unknown(ids) if ids.iter().any(|known| known == id) => {
                                return Err(Fault::Back);
                            }
                            Policy::Servers(published)
                                if published.iter().any(|(known, _)| known == id) =>
                            {
                                let name = match get_server(transaction, id)? {
                                    Some(existing) => text_of(&existing.name)?,
                                    None => "That server".to_owned(),
                                };
                                return Ok(Reply::Data(
                                    json!({ "archived": false, "problem": managed_server_refusal(&name) }),
                                ));
                            }
                            _ => {}
                        }
                    }
                    if get_server(transaction, id)?.is_none() {
                        return Ok(Reply::Data(
                            json!({ "archived": false, "problem": "That MCP server no longer exists." }),
                        ));
                    }
                    transaction
                        .execute(
                            "UPDATE mcp_servers SET archived_at = ?1, updated_at = ?1 WHERE id = ?2",
                            (now, id),
                        )
                        .map_err(internal)?;
                    Ok(Reply::Data(json!({ "archived": true, "problem": null })))
                })())
            })
            .map_err(internal)?
    }

    /// `setupFor`: the row, and the setup in force for it — a pack's over the row's own.
    fn setup_for(&self, server_id: &str) -> Result<Option<(Server, Option<Value>)>, Fault> {
        let server = self
            .store
            .read(|connection| Ok(get_server(connection, server_id)))
            .map_err(internal)??;
        Ok(server.map(|server| {
            let setup = server
                .name
                .as_str()
                .and_then(registry::pack_connector)
                .map(registry::pack_connector_setup)
                .or_else(|| server.connector.clone());
            (server, setup)
        }))
    }

    // `connectConnectorTokenCommand`.
    fn connect_token(&self, server_id: &str, values: &[(String, String)]) -> Handled {
        let keychain = self.keychain();
        let answer = |connected: bool, problem: Option<String>| {
            Ok(Reply::Data(
                json!({ "connected": connected, "problem": problem, "keychain": keychain.clone() }),
            ))
        };
        let Some((server, setup)) = self.setup_for(server_id)? else {
            return answer(false, Some("That server no longer exists.".into()));
        };
        let Some(setup) = setup else {
            return answer(
                false,
                Some(format!(
                    "\"{}\" is not a connector, so there is nothing to connect.",
                    text_of(&server.name)?
                )),
            );
        };
        let label = setup_label(&setup);
        if setup_kind(&setup) != "token" {
            return answer(
                false,
                Some(format!("\"{label}\" is not connected by pasting a value.")),
            );
        }
        let declared = setup_secret_names(&setup);
        let offered: Vec<&str> = values.iter().map(|(name, _)| name.as_str()).collect();
        let undeclared: Vec<&str> = offered
            .iter()
            .copied()
            .filter(|name| !declared.iter().any(|known| known == name))
            .collect();
        if !undeclared.is_empty() {
            return answer(
                false,
                Some(format!(
                    "\"{label}\" does not ask for {}.",
                    undeclared.join(", ")
                )),
            );
        }
        let servers = self.servers();
        let id = server.id_text.as_str();
        let stored = servers.set_names(id);
        let missing: Vec<&str> = declared
            .iter()
            .map(String::as_str)
            .filter(|name| !offered.contains(name) && !stored.iter().any(|known| known == name))
            .collect();
        if !missing.is_empty() {
            return answer(
                false,
                Some(format!("{label} also needs {}.", missing.join(", "))),
            );
        }
        // `input.values[name]` for a name not offered is inherited where `Object.prototype` has
        // the property: not a value this can store as the TypeScript would.
        if declared.iter().any(|name| {
            !offered.contains(&name.as_str()) && OBJECT_PROTOTYPE.contains(&name.as_str())
        }) {
            return Err(Fault::Back);
        }
        let mut before = Vec::new();
        for name in &declared {
            before.push((name.as_str(), servers.read(id, name)?));
        }
        let mut written: Vec<&str> = Vec::new();
        for name in &declared {
            let Some((_, value)) = values.iter().find(|(offered, _)| offered == name) else {
                continue;
            };
            match servers.store(id, name, value)? {
                Ok(()) => written.push(name),
                Err(reason) => {
                    let unrestored = roll_back(&servers, id, &written, &before)?;
                    let lost = match unrestored.as_slice() {
                        [] => String::new(),
                        [_] => format!(
                            " {label} had {} set before, and EO could not put it back — set it again.",
                            unrestored.join(", ")
                        ),
                        _ => format!(
                            " {label} had {} set before, and EO could not put them back — set them again.",
                            unrestored.join(", ")
                        ),
                    };
                    return answer(false, Some(format!("{reason}{lost}")));
                }
            }
        }
        answer(true, None)
    }

    // `disconnectConnectorCommand`.
    fn disconnect(&self, server_id: &str) -> Handled {
        let Some((server, setup)) = self.setup_for(server_id)? else {
            return Ok(Reply::Data(
                json!({ "disconnected": true, "problem": null }),
            ));
        };
        let Some(setup) = setup else {
            return Ok(Reply::Data(json!({
                "disconnected": false,
                "problem": format!(
                    "\"{}\" is not a connector, so there is nothing to disconnect.",
                    text_of(&server.name)?
                ),
            })));
        };
        let servers = self.servers();
        for name in setup_secret_names(&setup) {
            servers.clear(&server.id_text, &name)?;
        }
        Ok(Reply::Data(
            json!({ "disconnected": true, "problem": null }),
        ))
    }

    /// `listOrganisationSecretNames`: the names in `<userData>/organisation-secrets` that decrypt.
    fn organisation_names(&self) -> Result<Vec<String>, Fault> {
        let directory = self.secrets.user_data.join("organisation-secrets");
        let crypt = self.crypt();
        let mut names = Vec::new();
        for entry in read_dir_sorted(&directory) {
            let Some(name) = entry
                .strip_prefix(SECRET_PREFIX)
                .and_then(|rest| rest.strip_suffix(SECRET_SUFFIX))
            else {
                continue;
            };
            // Not filtered first: a file whose name is no name is refused by `fileFor`.
            let path = file_for(&directory, name)?;
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if crypt.decrypt_string(&bytes).is_ok() {
                names.push(name.to_owned());
            }
        }
        names.sort_by(|a, b| js::utf16_cmp(a, b));
        Ok(names)
    }

    /// `Object.keys(withoutReservedEnvironmentVariables(agentRunVariables(moduleSecrets, null)))
    /// .sort()`: the shared variables with a value, less the names EO sets itself.
    fn shared_variable_names(&self) -> Vec<String> {
        let directory = self.secrets.user_data.join("module-secrets");
        let mut names: Vec<String> = read_dir_sorted(&directory)
            .into_iter()
            .filter_map(|entry| {
                entry
                    .strip_prefix(VARIABLE_PREFIX)
                    .and_then(|rest| rest.strip_suffix(VARIABLE_SUFFIX))
                    .map(str::to_owned)
            })
            .filter(|name| is_name(name))
            .filter(|name| {
                let path = directory.join(format!("{VARIABLE_PREFIX}{name}{VARIABLE_SUFFIX}"));
                let Ok(bytes) = std::fs::read(&path) else {
                    return false;
                };
                let text = String::from_utf8_lossy(&bytes);
                matches!(
                    serde_json::from_str::<Value>(&text),
                    Ok(Value::Object(fields)) if matches!(fields.get("value"), Some(Value::String(value)) if !value.is_empty())
                )
            })
            .filter(|name| !reserved_variable(name))
            .collect();
        names.sort_by(|a, b| js::utf16_cmp(a, b));
        names.dedup();
        names
    }
}

/// `rollBack`: each name this call wrote put back as it was found, and the names that could
/// not be.
fn roll_back(
    servers: &ServerSecrets,
    id: &str,
    written: &[&str],
    before: &[(&str, Entry)],
) -> Result<Vec<String>, Fault> {
    let mut unrestored = Vec::new();
    for name in written {
        let prior = before
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, entry)| entry);
        if let Some(Entry::Value(value)) = prior {
            if servers.store(id, name, value)?.is_err() {
                unrestored.push((*name).to_owned());
            }
            continue;
        }
        servers.clear(id, name)?;
    }
    Ok(unrestored)
}

// ── The catalogue's rows ────────────────────────────────────────────

/// `mcp_servers`' columns, in the order [`to_server`] reads them.
const SERVER_COLUMNS: &str = "id, name, description, transport, command, args, url, headers, auth_kind, \
     bearer_token_env_name, env_names, enabled, created_at, updated_at, archived_at, connector";

/// A row as `toServer` makes it: JavaScript values, not yet held to any schema.
#[derive(Clone)]
struct Server {
    id: Value,
    /// The id as the paths and queries use it.
    id_text: String,
    name: Value,
    description: Value,
    config: Value,
    env_names: Value,
    enabled: bool,
    created_at: Value,
    updated_at: Value,
    archived_at: Value,
    /// `toConnector`: the setup as `ConnectorSetupSchema` reads it, or none.
    connector: Option<Value>,
}

/// A column as better-sqlite3 hands it to JavaScript. A BLOB (a Buffer) or a number JSON cannot
/// write is not reproduced: the backend answers for that row.
fn js_value(value: &Sql) -> Result<Value, Fault> {
    match value {
        Sql::Null => Ok(Value::Null),
        Sql::Integer(integer) => Ok(json!(integer)),
        Sql::Real(real) if real.is_finite() => Ok(js::number(*real)),
        Sql::Text(text) => Ok(Value::String(text.clone())),
        Sql::Real(_) | Sql::Blob(_) => Err(Fault::Back),
    }
}

/// A JSON column as drizzle reads it: `JSON.parse` of what the driver hands over, or the throw.
fn json_column(value: &Sql, what: &str) -> Result<Value, Fault> {
    let text = match value {
        Sql::Null => return Ok(Value::Null),
        Sql::Text(text) => text.clone(),
        Sql::Integer(number) => number.to_string(),
        Sql::Real(number) => js::number(*number).to_string(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    };
    serde_json::from_str(&text).map_err(|error| Fault::Internal(format!("{what}: {error}")))
}

/// `value ?? fallback`.
fn or(value: Value, fallback: Value) -> Value {
    if value.is_null() { fallback } else { value }
}

/// `toServer`.
fn to_server(row: Vec<Sql>) -> Result<Server, Fault> {
    let [
        id,
        name,
        description,
        transport,
        command,
        args,
        url,
        headers,
        auth_kind,
        bearer,
        env_names,
        enabled,
        created_at,
        updated_at,
        archived_at,
        connector,
    ]: [Sql; 16] = row
        .try_into()
        .map_err(|_| Fault::Internal("mcp_servers: a row of another shape".into()))?;
    // Drizzle maps every JSON column of the row as it reads it.
    let args = json_column(&args, "mcp_servers.args")?;
    let headers = json_column(&headers, "mcp_servers.headers")?;
    let env_names = json_column(&env_names, "mcp_servers.env_names")?;
    let connector = json_column(&connector, "mcp_servers.connector")?;
    let is = |value: &Sql, text: &str| matches!(value, Sql::Text(stored) if stored == text);
    let config = if is(&transport, "stdio") {
        json!({
            "transport": "stdio",
            "command": or(js_value(&command)?, json!("")),
            "args": or(args, json!([])),
        })
    } else {
        let auth = if is(&auth_kind, "bearer") {
            json!({ "kind": "bearer", "tokenEnvName": or(js_value(&bearer)?, json!("")) })
        } else if is(&auth_kind, "none") {
            json!({ "kind": "none" })
        } else {
            json!({ "kind": "header" })
        };
        json!({
            "transport": if is(&transport, "sse") { "sse" } else { "http" },
            "url": or(js_value(&url)?, json!("")),
            "headers": or(headers, json!({})),
            "auth": auth,
        })
    };
    let id_text = match &id {
        Sql::Text(text) => text.clone(),
        _ => return Err(Fault::Back),
    };
    let connector = match connector {
        Value::Null => None,
        stored => {
            let mut issues = Vec::new();
            connector_setup(&stored, &mut issues).filter(|_| issues.is_empty())
        }
    };
    Ok(Server {
        id: js_value(&id)?,
        id_text,
        name: js_value(&name)?,
        description: js_value(&description)?,
        config,
        env_names: or(env_names, json!([])),
        enabled: js::drizzle_bool(rusqlite::types::ValueRef::from(&enabled)),
        created_at: js_value(&created_at)?,
        updated_at: js_value(&updated_at)?,
        archived_at: js_value(&archived_at)?,
        connector,
    })
}

/// The rows a query answers, each read as `toServer` reads it.
fn servers_where(
    connection: &Connection,
    clause: &str,
    parameters: &[Sql],
) -> Result<Vec<Server>, Fault> {
    super::items::all(
        connection,
        &format!("SELECT {SERVER_COLUMNS} FROM mcp_servers {clause}"),
        parameters,
    )
    .map_err(Fault::Internal)?
    .into_iter()
    .map(to_server)
    .collect()
}

/// `listMcpServers(db, true)`: every row, by name.
fn all_servers(connection: &Connection) -> Result<Vec<Server>, Fault> {
    servers_where(connection, "ORDER BY name ASC", &[])
}

/// `getMcpServer(db, id)`.
fn get_server(connection: &Connection, id: &str) -> Result<Option<Server>, Fault> {
    Ok(
        servers_where(connection, "WHERE id = ?1 LIMIT 1", &[Sql::Text(id.into())])?
            .into_iter()
            .next(),
    )
}

/// `getMcpServerByName(db, name)`.
fn server_named(connection: &Connection, name: &str) -> Result<Option<Server>, Fault> {
    Ok(servers_where(
        connection,
        "WHERE name = ?1 LIMIT 1",
        &[Sql::Text(name.into())],
    )?
    .into_iter()
    .next())
}

/// A text value as a template literal writes it.
fn text_of(value: &Value) -> Result<String, Fault> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) => Ok(js::number(number.as_f64().unwrap_or(f64::NAN)).to_string()),
        Value::Null => Ok("null".into()),
        _ => Err(Fault::Back),
    }
}

// ── What the response schema makes of a row ─────────────────────────

/// Whether a value passes a response schema: as it leaves it, refused, or not known here.
pub(crate) enum Fit {
    Fits(Value),
    Unfit,
    Unknown,
}

/// `toView`, held to `McpServerViewSchema`.
fn server_view(servers: &ServerSecrets, server: &Server) -> Fit {
    let stored = servers.stored_names(&server.id_text);
    let mut set = Vec::new();
    let mut unreadable = Vec::new();
    for name in &stored {
        match servers.read(&server.id_text, name) {
            Ok(Entry::Value(_)) => set.push(name.as_str()),
            Ok(Entry::Unreadable) => unreadable.push(name.as_str()),
            _ => {}
        }
    }
    let declared = |names: &[&str]| -> Value {
        match &server.env_names {
            Value::Array(declared) => Value::Array(
                declared
                    .iter()
                    .filter(|name| name.as_str().is_some_and(|name| names.contains(&name)))
                    .cloned()
                    .collect(),
            ),
            _ => Value::Array(Vec::new()),
        }
    };
    let strings =
        |value: &Value| matches!(value, Value::Array(items) if items.iter().all(Value::is_string));
    let number = |value: &Value| value.is_number();
    let fits = server.id.is_string()
        && server.name.is_string()
        && server.description.is_string()
        && strings(&server.env_names)
        && number(&server.created_at)
        && number(&server.updated_at)
        && (server.archived_at.is_null() || number(&server.archived_at));
    if !fits {
        return Fit::Unfit;
    }
    let config = match config_fit(&server.config) {
        Fit::Fits(config) => config,
        other => return other,
    };
    Fit::Fits(json!({
        "id": server.id,
        "name": server.name,
        "description": server.description,
        "config": config,
        "envNames": server.env_names,
        "enabled": server.enabled,
        "createdAt": server.created_at,
        "updatedAt": server.updated_at,
        "archivedAt": server.archived_at,
        "connector": server.connector.clone().unwrap_or(Value::Null),
        "secretsSet": declared(&set),
        "secretsUnreadable": declared(&unreadable),
    }))
}

/// `McpServerConfigSchema`: a discriminated union on `transport`.
pub(crate) fn config_fit(config: &Value) -> Fit {
    let Value::Object(fields) = config else {
        return Fit::Unfit;
    };
    match fields.get("transport").and_then(Value::as_str) {
        Some("stdio") => {
            let command = fields.get("command").and_then(Value::as_str);
            let args = fields.get("args");
            match (command, args) {
                (Some(command), Some(Value::Array(args)))
                    if !command.is_empty() && args.iter().all(Value::is_string) =>
                {
                    Fit::Fits(json!({ "transport": "stdio", "command": command, "args": args }))
                }
                _ => Fit::Unfit,
            }
        }
        Some(transport @ ("http" | "sse")) => {
            let Some(headers) = fields.get("headers").and_then(string_record) else {
                return Fit::Unfit;
            };
            let Some(auth) = fields.get("auth").and_then(auth_fit) else {
                return Fit::Unfit;
            };
            let Some(url) = fields.get("url").and_then(Value::as_str) else {
                return Fit::Unfit;
            };
            match url_parses(url) {
                Some(true) => Fit::Fits(json!({
                    "transport": transport,
                    "url": js_trim(url),
                    "headers": headers,
                    "auth": auth,
                })),
                Some(false) => Fit::Unfit,
                None => Fit::Unknown,
            }
        }
        _ => Fit::Unfit,
    }
}

/// `z.record(z.string(), z.string())` of a value read back: a plain object of strings, its
/// `__proto__` key skipped, in JavaScript's own-key order.
fn string_record(value: &Value) -> Option<Value> {
    let Value::Object(fields) = value else {
        return None;
    };
    let mut out = Map::new();
    for (key, value) in js_key_order(fields) {
        if key == "__proto__" {
            continue;
        }
        out.insert(key.clone(), Value::String(value.as_str()?.to_owned()));
    }
    Some(Value::Object(out))
}

/// `McpRemoteAuthSchema`.
fn auth_fit(value: &Value) -> Option<Value> {
    let Value::Object(fields) = value else {
        return None;
    };
    match fields.get("kind").and_then(Value::as_str)? {
        "none" => Some(json!({ "kind": "none" })),
        "header" => Some(json!({ "kind": "header" })),
        "bearer" => {
            let name = fields.get("tokenEnvName")?.as_str()?;
            Some(json!({ "kind": "bearer", "tokenEnvName": name }))
        }
        _ => None,
    }
}

/// An object's keys in JavaScript's own-key order: array indices ascending, then the rest as
/// they were written.
fn js_key_order(fields: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |key: &str| -> Option<u32> {
        let number = key.parse::<u32>().ok()?;
        (number != u32::MAX && number.to_string() == key).then_some(number)
    };
    let mut indexed: Vec<(u32, (&String, &Value))> = fields
        .iter()
        .filter_map(|entry| index(entry.0).map(|number| (number, entry)))
        .collect();
    indexed.sort_by_key(|(number, _)| *number);
    indexed
        .into_iter()
        .map(|(_, entry)| entry)
        .chain(fields.iter().filter(|(key, _)| index(key).is_none()))
        .collect()
}

/// `z.url()`: whether `URL.canParse` accepts the trimmed text — `Some(true)`, `Some(false)`, or
/// `None` where this cannot be sure without WHATWG's whole parser.
///
/// Sure of: a C0 control nowhere (the parser strips some and keeps others); no scheme at all
/// (`^[A-Za-z][A-Za-z0-9+.-]*:` not matched), which fails; a non-special scheme without an
/// authority, whose path never fails; and a special scheme but `file` written `scheme://`, whose
/// authority is a plain host (ASCII letters, digits and hyphens in non-empty dot-separated labels,
/// none an `xn--` label, and not ending in a number unless it is a dotted quad of plain decimal
/// octets) and an optional port of digits, which parses when the port is at most 65535 — and
/// fails, whatever the host, when the port is not digits or is larger.
fn url_parses(text: &str) -> Option<bool> {
    let url = js_trim(text);
    if url.chars().any(|c| c < ' ' || c == '\u{7f}') {
        return None;
    }
    let scheme_end = url
        .find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))
        .unwrap_or(url.len());
    if !url.starts_with(|c: char| c.is_ascii_alphabetic()) || !url[scheme_end..].starts_with(':') {
        return Some(false);
    }
    let scheme = url[..scheme_end].to_ascii_lowercase();
    let rest = &url[scheme_end + 1..];
    match scheme.as_str() {
        "http" | "https" | "ws" | "wss" | "ftp" => {
            let after = rest.strip_prefix("//")?;
            if after.starts_with(['/', '\\']) {
                return None;
            }
            let end = after.find(['/', '?', '#', '\\']).unwrap_or(after.len());
            let authority = &after[..end];
            if authority.contains(['@', '[']) {
                return None;
            }
            let (host, port) = match authority.find(':') {
                Some(at) => (&authority[..at], Some(&authority[at + 1..])),
                None => (authority, None),
            };
            if let Some(port) = port {
                if !port.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Some(false);
                }
                let significant = port.trim_start_matches('0');
                if significant.len() > 5 || significant.parse::<u32>().unwrap_or(0) > 65_535 {
                    return Some(false);
                }
            }
            if host.is_empty() {
                return Some(false);
            }
            plain_host(host).then_some(true)
        }
        "file" => None,
        _ => (!rest.starts_with("//")).then_some(true),
    }
}

/// A host WHATWG's domain parsing certainly accepts (see [`url_parses`]).
fn plain_host(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    let labels: Vec<&str> = host.split('.').collect();
    let plain = labels.iter().all(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.to_ascii_lowercase().starts_with("xn--")
    });
    if !plain {
        return false;
    }
    let last = labels.last().copied().unwrap_or("");
    let numeric = last.bytes().all(|b| b.is_ascii_digit())
        || (last.len() >= 2
            && last[..2].eq_ignore_ascii_case("0x")
            && last[2..].bytes().all(|b| b.is_ascii_hexdigit()));
    if !numeric {
        return true;
    }
    labels.len() == 4
        && labels.iter().all(|label| {
            label.len() <= 3
                && label.bytes().all(|b| b.is_ascii_digit())
                && (*label == "0" || !label.starts_with('0'))
                && label.parse::<u16>().is_ok_and(|octet| octet <= 255)
        })
}

// ── Connectors ──────────────────────────────────────────────────────

/// `RESERVED_MCP_SERVER_NAMES`' sentences, keyed by the trimmed, lower-cased name.
const RESERVED: [(&str, &str); 3] = [
    (
        "eo",
        "is the name of EO's own MCP server, which every agent already has",
    ),
    (
        "repo",
        "is the name of the repository intelligence server EO gives an agent whose ticket has an index",
    ),
    (
        "eo_admin",
        "is the name of the administrative server EO serves its own system agent on",
    ),
];

/// `EO_SERVER_CAPABILITIES`.
const CAPABILITIES: [(&str, &str); 2] = [
    (
        "eo",
        "reads and updates your items and the comments on them",
    ),
    (
        "repo",
        "reads the code index of the repository an item names",
    ),
];

/// The properties every object inherits from `Object.prototype`, which a lookup on a plain
/// object finds when it has no such key of its own.
const OBJECT_PROTOTYPE: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// `reservedMcpServerName`, where it answers a sentence.
fn reserved_name(name: &str) -> Option<String> {
    let key = js_trim(name).to_lowercase();
    RESERVED
        .iter()
        .find(|(reserved, _)| *reserved == key)
        .map(|(reserved, what)| {
            format!(
                "\"{reserved}\" {what} — a second server by that name would shadow it. Pick another name."
            )
        })
}

/// Where `reservedMcpServerName` answers what `Object.prototype` holds under the lower-cased
/// name rather than a sentence (the port in `rust/core-schemas-mcpservers-rs` answers `null` for
/// `constructor` and `{}` for `__proto__`), as `problems.join("\n")` writes it.
fn inherited_name(name: &str) -> Option<&'static str> {
    match js_trim(name).to_lowercase().as_str() {
        "constructor" => Some(""),
        "__proto__" => Some("[object Object]"),
        _ => None,
    }
}

/// `isDeliverableMcpServer`.
fn deliverable(server: &Server) -> bool {
    let Some(name) = server.name.as_str() else {
        return false;
    };
    server.enabled
        && server.archived_at.is_null()
        && reserved_name(name).is_none()
        && inherited_name(name).is_none()
}

/// `sideEffectingServersByStep`'s first read (`connectors/sideEffects.ts`): the live servers that
/// can be delivered and whose setup — the pack's first, then the row's own — says they send
/// outside EO, as `(id, name)` by name. For the architect's draft validator (`core::roles`).
pub(crate) fn sending_servers(connection: &Connection) -> Result<Vec<(String, String)>, String> {
    let servers = all_servers(connection).map_err(|fault| match fault {
        Fault::Thrown(message) | Fault::Internal(message) => message,
        Fault::Back => "a row only the backend can read".to_owned(),
    })?;
    Ok(servers
        .into_iter()
        .filter(|server| server.archived_at.is_null() && deliverable(server))
        .filter(|server| {
            let name = server.name.as_str().unwrap_or_default();
            match super::registry::pack_connector(name) {
                Some(pack) => pack.side_effects == Some(true),
                None => server
                    .connector
                    .as_ref()
                    .is_some_and(|setup| setup.get("sideEffects") == Some(&Value::Bool(true))),
            }
        })
        .map(|server| {
            (
                server.id_text.clone(),
                server.name.as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect())
}

fn setup_label(setup: &Value) -> String {
    setup["label"].as_str().unwrap_or_default().to_owned()
}

fn setup_kind(setup: &Value) -> &str {
    setup["kind"].as_str().unwrap_or_default()
}

fn setup_secret_names(setup: &Value) -> Vec<String> {
    setup["secretNames"]
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// `toView` (`connectors/list.ts`), held to `ConnectorViewSchema`: the label it sorts by, and the
/// view, or `None` where the schema refuses it.
fn connector_view(
    servers: &ServerSecrets,
    server_name: &str,
    setup: &Value,
    server: Option<&Server>,
) -> Result<(String, Option<Value>), Fault> {
    let label = setup_label(setup);
    let names = setup_secret_names(setup);
    let stored = server.map(|server| servers.set_names(&server.id_text));
    let set: Vec<&String> = match &stored {
        None => Vec::new(),
        Some(stored) => names.iter().filter(|name| stored.contains(name)).collect(),
    };
    let missing: Vec<&str> = names
        .iter()
        .filter(|name| !set.contains(name))
        .map(String::as_str)
        .collect();
    let problem = if missing.is_empty() {
        None
    } else if setup_kind(setup) == "oauth" {
        Some(format!(
            "{label} is not connected yet — signing in stores {}.",
            missing.join(", ")
        ))
    } else {
        Some(format!(
            "{label} is not connected yet — EO still needs {}.",
            missing.join(", ")
        ))
    };
    let described = match server {
        None => String::new(),
        Some(server) => match &server.description {
            Value::String(text) => js_trim(text).to_owned(),
            _ => return Err(Fault::Back),
        },
    };
    let capability = if !described.is_empty() {
        Some(described)
    } else if let Some((_, words)) = CAPABILITIES.iter().find(|(name, _)| *name == server_name) {
        Some((*words).to_owned())
    } else if OBJECT_PROTOTYPE.contains(&server_name) {
        None
    } else {
        Some(server_name.to_owned())
    };
    let server_id = server.map_or(Value::Null, |server| server.id.clone());
    let view = capability.map(|capability| {
        json!({
            "serverId": server_id,
            "serverName": server_name,
            "label": label,
            "capability": capability,
            "setup": setup_kind(setup),
            "secretNames": names,
            "secretsSet": set,
            "connected": missing.is_empty(),
            "problem": problem,
            "deliverable": server.is_none_or(deliverable),
        })
    });
    Ok((label, view))
}

/// `reachableServerIds`: the catalogue servers attached to a dispatchable agent staffing `role`
/// (`listAgents`, `isDispatchable`, `getAgentAttachments`).
fn reachable_server_ids(
    connection: &Connection,
    role: &str,
    rows: &[Server],
) -> Result<HashSet<String>, Fault> {
    let agents = super::items::all(
        connection,
        "SELECT id, role, config, enabled, archived_at FROM agents ORDER BY rowid",
        &[],
    )
    .map_err(Fault::Internal)?;
    for agent in &agents {
        json_column(&agent[2], "agents.config")?;
    }
    let mut ids = HashSet::new();
    for agent in agents {
        let staffs = matches!(&agent[1], Sql::Text(stored) if stored == role);
        let dispatchable =
            js::drizzle_bool(rusqlite::types::ValueRef::from(&agent[3])) && agent[4] == Sql::Null;
        if !staffs || !dispatchable {
            continue;
        }
        // `listSkills(db, true)`, each row's files parsed as `toSkill` parses them.
        for skill in super::items::all(
            connection,
            "SELECT files FROM skills ORDER BY slug ASC",
            &[],
        )
        .map_err(Fault::Internal)?
        {
            json_column(&skill[0], "skills.files")?;
        }
        let attached: Vec<Sql> = super::items::all(
            connection,
            "SELECT server_id FROM agent_mcp_servers WHERE agent_id = ?1",
            &[agent[0].clone()],
        )
        .map_err(Fault::Internal)?
        .into_iter()
        .filter_map(|mut row| row.pop())
        .collect();
        super::items::all(
            connection,
            "SELECT skill_id FROM agent_skills WHERE agent_id = ?1",
            &[agent[0].clone()],
        )
        .map_err(Fault::Internal)?;
        for server in rows {
            if attached.contains(&Sql::Text(server.id_text.clone())) {
                ids.insert(server.id_text.clone());
            }
        }
    }
    Ok(ids)
}

// ── The organisation's policy ───────────────────────────────────────

/// `POLICY_KEY`.
const POLICY_KEY: &str = "policy.published";

/// What `readPolicy` makes of the stored policy, as far as these channels read it.
enum Policy {
    /// The published servers' ids and names: none for `NO_POLICY`, or a policy the schema
    /// refuses.
    Servers(Vec<(String, String)>),
    /// A policy whose reading turns on a URL this cannot vouch for: the ids it publishes.
    Unknown(Vec<String>),
}

/// `readPolicy(db)`.
fn read_policy(connection: &Connection) -> Result<Policy, Fault> {
    let stored = super::items::setting(connection, POLICY_KEY).map_err(Fault::Internal)?;
    Ok(match stored {
        None | Some(Value::Null) => Policy::Servers(Vec::new()),
        Some(stored) => parse_policy(&stored),
    })
}

/// `OrganisationPolicySchema.safeParse`, read as `NO_POLICY` where it fails.
fn parse_policy(stored: &Value) -> Policy {
    let none = Policy::Servers(Vec::new());
    let Value::Object(policy) = stored else {
        return none;
    };
    let strings =
        |value: &Value| matches!(value, Value::Array(items) if items.iter().all(Value::is_string));
    let allowed = policy
        .get("allowedBackends")
        .is_none_or(|value| value.is_null() || strings(value));
    let budget = policy.get("perPersonDailyBudgetCents").is_none_or(|value| {
        value.is_null()
            || value.as_f64().is_some_and(|cents| {
                cents >= 0.0 && cents.fract() == 0.0 && cents <= 9_007_199_254_740_991.0
            })
    });
    let secrets = policy.get("secretNames").is_none_or(strings);
    let published_at = policy
        .get("publishedAt")
        .is_none_or(|value| value.is_null() || value.is_number());
    let published_by = policy
        .get("publishedBy")
        .is_none_or(|value| value.is_null() || value.is_string());
    if !(allowed && budget && secrets && published_at && published_by) {
        return none;
    }
    let servers = match policy.get("mcpServers") {
        None => return Policy::Servers(Vec::new()),
        Some(Value::Array(servers)) => servers,
        Some(_) => return none,
    };
    let mut published = Vec::new();
    let mut unknown = false;
    for server in servers {
        let Value::Object(server) = server else {
            return none;
        };
        let (Some(Value::String(id)), Some(Value::String(name))) =
            (server.get("id"), server.get("name"))
        else {
            return none;
        };
        let description = server.get("description").is_none_or(Value::is_string);
        let env_names = server.get("envNames").is_none_or(strings);
        if !description || !env_names {
            return none;
        }
        match server.get("config").map_or(Fit::Unfit, config_fit) {
            Fit::Unfit => return none,
            Fit::Unknown => unknown = true,
            Fit::Fits(_) => {}
        }
        published.push((id.clone(), name.clone()));
    }
    if unknown {
        Policy::Unknown(published.into_iter().map(|(id, _)| id).collect())
    } else {
        Policy::Servers(published)
    }
}

/// `unavailableServerProblem`.
fn unavailable_server_problem(name: &str) -> String {
    format!(
        "Your organisation publishes an MCP server called \"{name}\" and this machine has not installed it, because a server of your own already has that name. Rename yours and it arrives on the next sync — or ask your admin to rename theirs. Until then your agents are served your version, not your organisation's."
    )
}

/// `managedServerRefusal`.
fn managed_server_refusal(name: &str) -> String {
    format!(
        "\"{name}\" was published by your organisation, so how it is reached is not editable here — a local change would be undone by the next sync, and until then this machine would be running something the name does not describe. You can still switch it off for this machine, and you can still set your own values for the variables it needs. Ask your admin to change the definition."
    )
}

// ── Saving a server ─────────────────────────────────────────────────

/// `saveMcpServerCommand` once `isTheRecord()` is known.
fn save_server(
    transaction: &Connection,
    servers: &ServerSecrets,
    draft: &Draft,
    the_record: bool,
    now: i64,
    mint: &dyn Fn() -> String,
) -> Handled {
    // `policyProtectingCopies(db, isTheRecord())`, read whatever the draft names.
    let policy = if the_record {
        Policy::Servers(Vec::new())
    } else {
        read_policy(transaction)?
    };
    if let Some(id) = &draft.id {
        match policy {
            Policy::Unknown(ids) if ids.contains(id) => return Ok(Reply::Back),
            Policy::Servers(published) if published.iter().any(|(known, _)| known == id) => {
                let name = match get_server(transaction, id)? {
                    Some(existing) => text_of(&existing.name)?,
                    None => draft.name.clone(),
                };
                return Ok(Reply::Data(json!({
                    "saved": false,
                    "server": null,
                    "problem": managed_server_refusal(&name),
                })));
            }
            _ => {}
        }
    }
    let refused = |problem: String| {
        Ok(Reply::Data(
            json!({ "saved": false, "server": null, "problem": problem }),
        ))
    };
    let read = match read_draft(draft) {
        Ok(read) => read,
        Err(problems) => return refused(problems.join("\n")),
    };
    let existing = match &draft.id {
        None => None,
        Some(id) => match get_server(transaction, id)? {
            Some(existing) => Some(existing),
            None => return refused(format!("No MCP server {id}.")),
        },
    };
    if let Some(by_name) = server_named(transaction, &read.name)?
        && existing
            .as_ref()
            .is_none_or(|existing| by_name.id != existing.id)
    {
        return refused(format!(
            "Another MCP server is already called \"{}\".",
            read.name
        ));
    }
    // A URL this cannot vouch for: the backend saves it, before anything is written here.
    if let Fit::Unknown = config_fit(&read.config) {
        return Ok(Reply::Back);
    }
    let connector = match &read.connector {
        Connector::Absent => existing
            .as_ref()
            .and_then(|existing| existing.connector.clone()),
        Connector::Null => None,
        Connector::Setup(setup) => Some(setup.clone()),
    };
    let mut env_names = read.env_names.clone();
    if let Some(connector) = &connector {
        for name in setup_secret_names(connector) {
            if !env_names.contains(&name) {
                env_names.push(name);
            }
        }
    }
    let description = match (&read.description, &existing) {
        (Some(description), _) => Value::String(description.clone()),
        (None, Some(existing)) => existing.description.clone(),
        (None, None) => json!(""),
    };
    let enabled = read
        .enabled
        .or_else(|| existing.as_ref().map(|existing| existing.enabled))
        .unwrap_or(true);
    let config = &read.config;
    let stdio = config["transport"] == "stdio";
    let column = |value: &Value| -> Sql {
        match value {
            Value::Null => Sql::Null,
            Value::String(text) => Sql::Text(text.clone()),
            other => Sql::Text(other.to_string()),
        }
    };
    let (command, args, url, headers, auth_kind, bearer) = if stdio {
        (
            column(&config["command"]),
            config["args"].to_string(),
            Sql::Null,
            "{}".to_owned(),
            "header".to_owned(),
            Sql::Null,
        )
    } else {
        let kind = config["auth"]["kind"]
            .as_str()
            .unwrap_or("header")
            .to_owned();
        let bearer = if kind == "bearer" {
            column(&config["auth"]["tokenEnvName"])
        } else {
            Sql::Null
        };
        (
            Sql::Null,
            "[]".to_owned(),
            column(&config["url"]),
            config["headers"].to_string(),
            kind,
            bearer,
        )
    };
    let transport = config["transport"].as_str().unwrap_or("stdio").to_owned();
    let connector_column = connector
        .as_ref()
        .map_or(Sql::Null, |connector| Sql::Text(connector.to_string()));
    let env_column = Value::from(env_names).to_string();
    let id = match &existing {
        Some(existing) => {
            transaction
                .execute(
                    "UPDATE mcp_servers SET name = ?1, description = ?2, transport = ?3, command = ?4, args = ?5, \
                     url = ?6, headers = ?7, auth_kind = ?8, bearer_token_env_name = ?9, env_names = ?10, \
                     enabled = ?11, connector = ?12, updated_at = ?13 WHERE id = ?14",
                    rusqlite::params![
                        read.name,
                        column(&description),
                        transport,
                        command,
                        args,
                        url,
                        headers,
                        auth_kind,
                        bearer,
                        env_column,
                        i64::from(enabled),
                        connector_column,
                        now,
                        existing.id_text,
                    ],
                )
                .map_err(internal)?;
            existing.id_text.clone()
        }
        None => {
            let id = mint();
            transaction
                .execute(
                    "INSERT INTO mcp_servers (id, name, description, transport, command, args, url, headers, \
                     auth_kind, bearer_token_env_name, env_names, enabled, created_at, updated_at, archived_at, \
                     connector) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, NULL, ?14)",
                    rusqlite::params![
                        id,
                        read.name,
                        column(&description),
                        transport,
                        command,
                        args,
                        url,
                        headers,
                        auth_kind,
                        bearer,
                        env_column,
                        i64::from(enabled),
                        now,
                        connector_column,
                    ],
                )
                .map_err(internal)?;
            id
        }
    };
    let Some(server) = get_server(transaction, &id)? else {
        return Err(Fault::Internal("the saved row is gone".into()));
    };
    Ok(match server_view(servers, &server) {
        Fit::Fits(view) => Reply::Data(json!({ "saved": true, "server": view, "problem": null })),
        _ => Reply::Unfit,
    })
}

/// `McpServerDraftSchema`'s output.
struct Draft {
    id: Option<String>,
    name: String,
    description: Option<String>,
    transport: String,
    command: Option<String>,
    args: Vec<String>,
    url: Option<String>,
    /// In the record's own-key order.
    headers: Vec<(String, String)>,
    auth_kind: String,
    bearer: Option<String>,
    env_names: Vec<String>,
    enabled: Option<bool>,
    connector: Connector,
}

/// `connector: ConnectorSetupSchema.nullable().optional()`.
#[derive(Clone)]
enum Connector {
    Absent,
    Null,
    /// The setup as the schema leaves it.
    Setup(Value),
}

/// `readMcpServerDraft`'s success.
struct ReadDraft {
    name: String,
    description: Option<String>,
    config: Value,
    env_names: Vec<String>,
    enabled: Option<bool>,
    connector: Connector,
}

const NOT_AN_ENV_NAME: &str = "is not an environment-variable name: use letters, digits and underscores, not starting with a digit.";

/// `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn is_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// `MCP_SERVER_NAME_PATTERN`.
fn server_name_ok(name: &str) -> bool {
    let lower_or_digit = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let mut chars = name.chars();
    chars.next().is_some_and(lower_or_digit)
        && chars.all(|c| lower_or_digit(c) || c == '_' || c == '-')
}

/// `HEADER_NAME_PATTERN`.
fn header_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
}

/// `HttpUrlFault`.
enum UrlFault {
    Empty,
    NoScheme,
    NotHttp(String),
    NoHost,
}

/// `httpUrlFault` (`schemas/httpUrl.ts`).
fn http_url_fault(url: &str) -> Option<UrlFault> {
    if url.is_empty() {
        return Some(UrlFault::Empty);
    }
    let scheme_len = url
        .find(|c: char| !(c.is_ascii_alphanumeric() || "+.-".contains(c)))
        .unwrap_or(url.len());
    if !url.starts_with(|c: char| c.is_ascii_alphabetic()) || !url[scheme_len..].starts_with("://")
    {
        return Some(UrlFault::NoScheme);
    }
    let protocol = url[..scheme_len].to_ascii_lowercase();
    if protocol != "http" && protocol != "https" {
        return Some(UrlFault::NotHttp(protocol));
    }
    let rest = &url[scheme_len + 3..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.is_empty().then_some(UrlFault::NoHost)
}

/// `remoteUrlProblem`.
fn remote_url_problem(url: &str) -> Option<String> {
    Some(match http_url_fault(url)? {
        UrlFault::Empty => "A remote server needs a URL.".into(),
        UrlFault::NoScheme => format!(
            "\"{url}\" is not a URL — a remote server's address starts with http:// or https://."
        ),
        UrlFault::NotHttp(protocol) => {
            format!("A remote server's URL has to be http or https — \"{url}\" is {protocol}.")
        }
        UrlFault::NoHost => format!("\"{url}\" has no host in it."),
    })
}

/// `oauthUrlProblems`, the role written as it is and capitalised.
fn oauth_url_problems(url: &str, role: &str, capital: &str) -> Option<String> {
    let trimmed = js_trim(url);
    Some(match http_url_fault(trimmed)? {
        UrlFault::Empty => format!("An OAuth connector needs {role}."),
        UrlFault::NoScheme => {
            format!("{capital} is not a URL — \"{trimmed}\" has to start with http:// or https://.")
        }
        UrlFault::NotHttp(protocol) => {
            format!("{capital} has to be http or https — \"{trimmed}\" is {protocol}.")
        }
        UrlFault::NoHost => format!("{capital} has no host in it — \"{trimmed}\"."),
    })
}

/// `connectorSetupProblems`.
fn connector_setup_problems(setup: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let label = setup_label(setup);
    if js_trim(&label).is_empty() {
        problems.push("A connector needs a name to put on its Connect button.".to_owned());
    }
    let names = setup_secret_names(setup);
    let mut seen: Vec<&str> = Vec::new();
    for name in &names {
        if !is_name(name) {
            problems.push(format!("\"{name}\" {NOT_AN_ENV_NAME}"));
            continue;
        }
        if seen.contains(&name.as_str()) {
            problems.push(format!(
                "\"{name}\" is listed twice — one name holds one value."
            ));
        }
        seen.push(name);
    }
    match setup_kind(setup) {
        "oauth" => {
            let Value::Object(oauth) = &setup["oauth"] else {
                problems.push(format!("\"{label}\" signs in with OAuth but says nothing about where — it needs an authorize URL, a token URL and a client id."));
                return problems;
            };
            let text = |key: &str| oauth.get(key).and_then(Value::as_str).unwrap_or_default();
            problems.extend(oauth_url_problems(
                text("authorizeUrl"),
                "the URL the person is sent to",
                "The URL the person is sent to",
            ));
            problems.extend(oauth_url_problems(
                text("tokenUrl"),
                "the URL the code is exchanged at",
                "The URL the code is exchanged at",
            ));
            if js_trim(text("clientId")).is_empty() {
                problems.push("An OAuth connector needs a client id.".to_owned());
            }
            let token = text("tokenSecretName");
            if !names.iter().any(|name| name == token) {
                problems.push(format!(
                    "\"{token}\" is where the token would be stored, but it is not one of the secrets \"{label}\" declares."
                ));
            }
            let extra: Vec<&str> = names
                .iter()
                .map(String::as_str)
                .filter(|name| *name != token)
                .collect();
            if !extra.is_empty() {
                problems.push(format!(
                    "\"{label}\" signs in with OAuth, which stores one value — so it cannot also ask for {}. A connector that needs a value somebody types is a `token` connector.",
                    extra.join(", ")
                ));
            }
        }
        "token" if names.is_empty() => problems.push(format!(
            "\"{label}\" is connected by pasting a value, but declares no secret to paste it into."
        )),
        "none" if !names.is_empty() => problems.push(format!(
            "\"{label}\" has nothing to connect, so it cannot need {} — there would be no button to set them with. Say `token` or `oauth` if it needs a value.",
            names.join(", ")
        )),
        _ => {}
    }
    problems
}

/// `readMcpServerDraft`, as the backend runs it (the port in `rust/core-schemas-mcpservers-rs`):
/// the narrowed server, or its problems as `problems.join("\n")` writes them.
fn read_draft(draft: &Draft) -> Result<ReadDraft, Vec<String>> {
    let mut problems: Vec<String> = Vec::new();
    let name = js_trim(&draft.name).to_owned();
    // What `Object.prototype` answered for the name, which is no sentence: it leads `problems`.
    let lead = inherited_name(&name).filter(|_| !name.is_empty());
    if name.is_empty() {
        problems.push("A server needs a name.".to_owned());
    } else if let Some(reserved) = reserved_name(&name) {
        problems.push(reserved);
    } else if lead.is_none() && !server_name_ok(&name) {
        problems.push(format!("\"{name}\" cannot be a server name: it is the key the model sees in every tool id, so use lowercase letters, digits, hyphens and underscores, starting with a letter or digit."));
    }

    let mut env_names: Vec<String> = Vec::new();
    for env_name in &draft.env_names {
        if !is_name(env_name) {
            problems.push(format!("\"{env_name}\" {NOT_AN_ENV_NAME}"));
        } else if env_names.contains(env_name) {
            problems.push(format!(
                "\"{env_name}\" is listed twice — one name holds one value."
            ));
        } else {
            env_names.push(env_name.clone());
        }
    }

    if let Connector::Setup(setup) = &draft.connector {
        problems.extend(connector_setup_problems(setup));
        for name in setup_secret_names(setup) {
            if is_name(&name) && !env_names.contains(&name) {
                env_names.push(name);
            }
        }
    }

    let config = if draft.transport == "stdio" {
        let command = js_trim(draft.command.as_deref().unwrap_or_default());
        if command.is_empty() {
            problems.push("A stdio server needs a command to run.".to_owned());
            None
        } else {
            Some(json!({ "transport": "stdio", "command": command, "args": draft.args }))
        }
    } else {
        let url = js_trim(draft.url.as_deref().unwrap_or_default()).to_owned();
        let url_problem = remote_url_problem(&url);
        let url_ok = url_problem.is_none();
        problems.extend(url_problem);
        for (header, _) in &draft.headers {
            if !header_name_ok(header) {
                problems.push(format!("\"{header}\" is not an HTTP header name."));
            }
        }
        let auth = if draft.auth_kind == "bearer" {
            let token = js_trim(draft.bearer.as_deref().unwrap_or_default()).to_owned();
            if token.is_empty() {
                problems.push("A bearer server needs the name of the environment variable that holds its token — the name, not the token.".to_owned());
                None
            } else if !is_name(&token) {
                problems.push(format!("\"{token}\" {NOT_AN_ENV_NAME}"));
                None
            } else {
                if !env_names.contains(&token) {
                    env_names.push(token.clone());
                }
                Some(json!({ "kind": "bearer", "tokenEnvName": token }))
            }
        } else {
            Some(json!({ "kind": draft.auth_kind }))
        };
        let headers: Map<String, Value> = draft
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), Value::String(value.clone())))
            .collect();
        auth.filter(|_| url_ok).map(|auth| {
            json!({
                "transport": if draft.transport == "http" { "http" } else { "sse" },
                "url": url,
                "headers": headers,
                "auth": auth,
            })
        })
    };

    match config {
        Some(config) if problems.is_empty() && lead.is_none() => Ok(ReadDraft {
            name,
            description: draft
                .description
                .as_deref()
                .map(|description| js_trim(description).to_owned()),
            config,
            env_names,
            enabled: draft.enabled,
            connector: draft.connector.clone(),
        }),
        _ => Err(lead
            .map(str::to_owned)
            .into_iter()
            .chain(problems)
            .collect()),
    }
}

// ── The payloads, checked as zod checks them ────────────────────────

type Issues = Vec<String>;

/// `z.object({ includeArchived: z.boolean().optional() })`, as `includeArchived ?? false`.
fn check_list(payload: Option<&Value>) -> Result<bool, Issues> {
    let fields = super::object(payload)?;
    match fields.get("includeArchived") {
        None => Ok(false),
        Some(Value::Bool(include)) => Ok(*include),
        other => Err(vec![super::expected("boolean", other)]),
    }
}

/// `z.object({ role: z.string().nullable().default(null) })`.
fn check_role(payload: Option<&Value>) -> Result<Option<String>, Issues> {
    let fields = super::object(payload)?;
    match fields.get("role") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(role)) => Ok(Some(role.clone())),
        other => Err(vec![super::expected("string", other)]),
    }
}

/// `z.object({ <key>: z.string() })`.
fn check_id(payload: Option<&Value>, key: &str) -> Result<String, Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let id = string(fields, key, &mut issues);
    done(issues, id)
}

/// `z.object({ id: z.string(), enabled: z.boolean() })`.
fn check_enabled(payload: Option<&Value>) -> Result<(String, bool), Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let id = string(fields, "id", &mut issues);
    let enabled = match fields.get("enabled") {
        Some(Value::Bool(enabled)) => Some(*enabled),
        other => {
            issues.push(super::expected("boolean", other));
            None
        }
    };
    done(issues, id.zip(enabled))
}

/// `connectors:connectToken`: `{ serverId, values: z.record(<name>, z.string().min(1)) }`.
fn check_token(payload: Option<&Value>) -> Result<(String, Vec<(String, String)>), Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let server = string(fields, "serverId", &mut issues);
    let values = match fields.get("values") {
        Some(Value::Object(values)) => {
            let mut out = Vec::new();
            for (key, value) in js_key_order(values) {
                if key == "__proto__" {
                    continue;
                }
                if !is_name(key) {
                    issues.push("Invalid key in record".to_owned());
                    continue;
                }
                match value {
                    Value::String(text) if text.is_empty() => {
                        issues.push("Too small: expected string to have >=1 characters".into());
                    }
                    Value::String(text) => out.push((key.clone(), text.clone())),
                    other => issues.push(super::expected("string", Some(other))),
                }
            }
            Some(out)
        }
        other => {
            issues.push(super::expected("record", other));
            None
        }
    };
    done(issues, server.zip(values))
}

/// `McpServerDraftSchema`.
fn check_draft(payload: Option<&Value>) -> Result<Draft, Issues> {
    let fields = super::object(payload)?;
    let mut issues = Vec::new();
    let id = optional_string(fields, "id", &mut issues);
    let name = string(fields, "name", &mut issues);
    let description = optional_string(fields, "description", &mut issues);
    let transport = choice(
        fields,
        "transport",
        &["stdio", "http", "sse"],
        None,
        &mut issues,
    );
    let command = nullable_string(fields, "command", &mut issues);
    let args = string_list(fields, "args", &mut issues);
    let url = nullable_string(fields, "url", &mut issues);
    let headers = match fields.get("headers") {
        None => Some(Vec::new()),
        Some(Value::Object(headers)) => {
            let mut out = Vec::new();
            for (key, value) in js_key_order(headers) {
                if key == "__proto__" {
                    continue;
                }
                match value {
                    Value::String(text) => out.push((key.clone(), text.clone())),
                    other => issues.push(super::expected("string", Some(other))),
                }
            }
            Some(out)
        }
        other => {
            issues.push(super::expected("record", other));
            None
        }
    };
    let auth_kind = choice(
        fields,
        "authKind",
        &["none", "bearer", "header"],
        Some("header"),
        &mut issues,
    );
    let bearer = nullable_string(fields, "bearerTokenEnvName", &mut issues);
    let env_names = string_list(fields, "envNames", &mut issues);
    let enabled = match fields.get("enabled") {
        None => Some(None),
        Some(Value::Bool(enabled)) => Some(Some(*enabled)),
        other => {
            issues.push(super::expected("boolean", other));
            None
        }
    };
    let connector = match fields.get("connector") {
        None => Some(Connector::Absent),
        Some(Value::Null) => Some(Connector::Null),
        Some(setup) => connector_setup(setup, &mut issues).map(Connector::Setup),
    };
    if !issues.is_empty() {
        return Err(issues);
    }
    match (
        id,
        name,
        description,
        transport,
        command,
        args,
        url,
        headers,
        auth_kind,
        bearer,
        env_names,
        enabled,
        connector,
    ) {
        (
            Some(id),
            Some(name),
            Some(description),
            Some(transport),
            Some(command),
            Some(args),
            Some(url),
            Some(headers),
            Some(auth_kind),
            Some(bearer),
            Some(env_names),
            Some(enabled),
            Some(connector),
        ) => Ok(Draft {
            id,
            name,
            description,
            transport,
            command,
            args,
            url,
            headers,
            auth_kind,
            bearer,
            env_names,
            enabled,
            connector,
        }),
        _ => Err(issues),
    }
}

/// `ConnectorSetupSchema`: the setup as the schema leaves it (keys in the schema's order,
/// unknown ones dropped, defaults filled in), its issues pushed in zod's order.
fn connector_setup(value: &Value, issues: &mut Issues) -> Option<Value> {
    let Value::Object(fields) = value else {
        issues.push(super::expected("object", Some(value)));
        return None;
    };
    let label = string(fields, "label", issues);
    let kind = choice(fields, "kind", &["token", "oauth", "none"], None, issues);
    let secret_names = string_list(fields, "secretNames", issues);
    let oauth = match fields.get("oauth") {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::Object(oauth)) => {
            let authorize = string(oauth, "authorizeUrl", issues);
            let token = string(oauth, "tokenUrl", issues);
            let client = string(oauth, "clientId", issues);
            let scopes = string_list(oauth, "scopes", issues);
            let secret = string(oauth, "tokenSecretName", issues);
            match (authorize, token, client, scopes, secret) {
                (Some(authorize), Some(token), Some(client), Some(scopes), Some(secret)) => {
                    Some(json!({
                        "authorizeUrl": authorize,
                        "tokenUrl": token,
                        "clientId": client,
                        "scopes": scopes,
                        "tokenSecretName": secret,
                    }))
                }
                _ => None,
            }
        }
        other => {
            issues.push(super::expected("object", other));
            None
        }
    };
    let side_effects = match fields.get("sideEffects") {
        None => Some(None),
        Some(Value::Bool(flag)) => Some(Some(*flag)),
        other => {
            issues.push(super::expected("boolean", other));
            None
        }
    };
    let (Some(label), Some(kind), Some(secret_names), Some(oauth), Some(side_effects)) =
        (label, kind, secret_names, oauth, side_effects)
    else {
        return None;
    };
    let mut setup = Map::new();
    setup.insert("label".into(), Value::String(label));
    setup.insert("kind".into(), Value::String(kind));
    setup.insert("secretNames".into(), json!(secret_names));
    setup.insert("oauth".into(), oauth);
    if let Some(flag) = side_effects {
        setup.insert("sideEffects".into(), Value::Bool(flag));
    }
    Some(Value::Object(setup))
}

/// `z.string()`.
fn string(fields: &Map<String, Value>, key: &str, issues: &mut Issues) -> Option<String> {
    match fields.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    }
}

/// `z.string().optional()`.
fn optional_string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Issues,
) -> Option<Option<String>> {
    match fields.get(key) {
        None => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    }
}

/// `z.string().nullable().default(null)`.
fn nullable_string(
    fields: &Map<String, Value>,
    key: &str,
    issues: &mut Issues,
) -> Option<Option<String>> {
    match fields.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(super::expected("string", other));
            None
        }
    }
}

/// `z.array(z.string()).default([])`: one issue for what is no list, one for each element that
/// is no string.
fn string_list(fields: &Map<String, Value>, key: &str, issues: &mut Issues) -> Option<Vec<String>> {
    match fields.get(key) {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            let mut fine = true;
            for item in items {
                match item {
                    Value::String(text) => out.push(text.clone()),
                    other => {
                        issues.push(super::expected("string", Some(other)));
                        fine = false;
                    }
                }
            }
            fine.then_some(out)
        }
        other => {
            issues.push(super::expected("array", other));
            None
        }
    }
}

/// `z.enum([...])`, with its `.default(...)` where it has one.
fn choice(
    fields: &Map<String, Value>,
    key: &str,
    options: &[&str],
    default: Option<&str>,
    issues: &mut Issues,
) -> Option<String> {
    match (fields.get(key), default) {
        (None, Some(default)) => Some(default.to_owned()),
        (Some(Value::String(text)), _) if options.contains(&text.as_str()) => Some(text.clone()),
        _ => {
            let quoted: Vec<String> = options
                .iter()
                .map(|option| format!("\"{option}\""))
                .collect();
            issues.push(format!(
                "Invalid option: expected one of {}",
                quoted.join("|")
            ));
            None
        }
    }
}

fn done<T>(issues: Issues, value: Option<T>) -> Result<T, Issues> {
    match value {
        Some(value) if issues.is_empty() => Ok(value),
        _ => Err(issues),
    }
}

// ── The secret files ────────────────────────────────────────────────

const SECRET_PREFIX: &str = "secret-";
const SECRET_SUFFIX: &str = ".bin";
const VARIABLE_PREFIX: &str = "variable-";
const VARIABLE_SUFFIX: &str = ".json";

/// What `mcpKeychainStatus` says of the keychain.
struct KeychainStatus {
    available: bool,
    backend: String,
    weak: bool,
    warning: Option<&'static str>,
}

impl KeychainStatus {
    fn value(&self) -> Value {
        json!({ "available": self.available, "backend": self.backend, "weak": self.weak, "warning": self.warning })
    }
}

/// `mcpKeychainStatus`, from `isEncryptionAvailable()` and `getSelectedStorageBackend()`.
fn keychain_status(backend: &str, available: bool) -> KeychainStatus {
    if !available {
        return KeychainStatus {
            available: false,
            backend: backend.to_owned(),
            weak: false,
            warning: Some(
                "This machine has no OS keychain available, so EO cannot hold an MCP server's secrets safely. On Linux that usually means no keyring is running (gnome-keyring or kwallet).",
            ),
        };
    }
    if backend == "basic_text" {
        return KeychainStatus {
            available: true,
            backend: backend.to_owned(),
            weak: true,
            warning: Some(
                "This machine's keychain is unlocked storage in disguise: Electron fell back to its `basic_text` backend, which uses a fixed password, so anything running as you could read an MCP server's token. Start a keyring (gnome-keyring or kwallet) and set the value again.",
            ),
        };
    }
    KeychainStatus {
        available: true,
        backend: backend.to_owned(),
        weak: false,
        warning: None,
    }
}

/// What a name holds for one server (`McpSecretRead`).
enum Entry {
    Value(String),
    Absent,
    Unreadable,
}

/// `fileFor`: the name checked rather than escaped, or the throw.
fn file_for(directory: &Path, name: &str) -> Result<PathBuf, Fault> {
    if is_name(name) {
        Ok(directory.join(format!("{SECRET_PREFIX}{name}{SECRET_SUFFIX}")))
    } else {
        Err(refusing(name))
    }
}

/// `new Error(\`refusing to build a secret path from ${JSON.stringify(name)}\`)`, as
/// `String(error)` writes it.
fn refusing(name: &str) -> Fault {
    Fault::Thrown(format!(
        "Error: refusing to build a secret path from {}",
        Value::String(name.to_owned())
    ))
}

/// `readdirSync`'s names, as libuv's `scandir` sorts them (by bytes), or none when it fails.
fn read_dir_sorted(directory: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<OsString> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .collect();
    names.sort_unstable_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
    names
        .into_iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

/// `writeFileSync(path, bytes, { mode: 0o600 })`.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

/// `mcp/serverSecrets.ts`, over `<userData>/mcp-server-secrets`.
struct ServerSecrets {
    directory: PathBuf,
    crypt: OsCrypt,
    /// `getSelectedStorageBackend()`.
    backend: String,
}

impl ServerSecrets {
    /// `directoryFor`: the id checked, since EO minted it.
    fn directory_for(&self, server: &str) -> Result<PathBuf, Fault> {
        if !server.is_empty()
            && server
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            Ok(self.directory.join(server))
        } else {
            Err(refusing(server))
        }
    }

    /// `storedNames`: every name with a value file, readable or not, by name.
    fn stored_names(&self, server: &str) -> Vec<String> {
        let Ok(directory) = self.directory_for(server) else {
            return Vec::new();
        };
        let mut names: Vec<String> = read_dir_sorted(&directory)
            .into_iter()
            .filter_map(|entry| {
                entry
                    .strip_prefix(SECRET_PREFIX)
                    .and_then(|rest| rest.strip_suffix(SECRET_SUFFIX))
                    .map(str::to_owned)
            })
            .filter(|name| is_name(name))
            .collect();
        names.sort_by(|a, b| js::utf16_cmp(a, b));
        names
    }

    /// `readMcpServerSecretEntry`: any failed read is absent.
    fn read(&self, server: &str, name: &str) -> Result<Entry, Fault> {
        let path = file_for(&self.directory_for(server)?, name)?;
        Ok(match std::fs::read(&path) {
            Err(_) => Entry::Absent,
            Ok(bytes) => match self.crypt.decrypt_string(&bytes) {
                Ok(value) => Entry::Value(value),
                Err(_) => Entry::Unreadable,
            },
        })
    }

    /// `listMcpServerSecretNames`: the names whose value decrypts.
    fn set_names(&self, server: &str) -> Vec<String> {
        self.stored_names(server)
            .into_iter()
            .filter(|name| matches!(self.read(server, name), Ok(Entry::Value(_))))
            .collect()
    }

    /// `storeMcpServerSecret`: a failure of the keychain or the disk is a sentence.
    fn store(
        &self,
        server: &str,
        name: &str,
        value: &str,
    ) -> Result<Result<(), &'static str>, Fault> {
        let keychain = keychain_status(&self.backend, self.crypt.is_available());
        if !keychain.available || keychain.weak {
            return Ok(Err(keychain
                .warning
                .unwrap_or("This machine has no keychain EO can use.")));
        }
        let directory = self.directory_for(server)?;
        let path = file_for(&directory, name)?;
        let Ok(encrypted) = self.crypt.encrypt_string(value) else {
            return Ok(Err(
                "This machine's keychain refused to encrypt that value, so nothing was stored. That usually means the keyring has locked or gone away since EO started — unlock it, or restart EO, and set the value again.",
            ));
        };
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            builder.mode(0o700);
        }
        if builder
            .create(&directory)
            .and_then(|()| write_private(&path, &encrypted))
            .is_err()
        {
            return Ok(Err(
                "EO encrypted that value but could not write it to its own storage on this machine, so nothing was stored. Check that EO's data directory is writable and has space, and set the value again.",
            ));
        }
        Ok(Ok(()))
    }

    /// `clearMcpServerSecret`: `rmSync(path, { force: true })`.
    fn clear(&self, server: &str, name: &str) -> Result<(), Fault> {
        let path = file_for(&self.directory_for(server)?, name)?;
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(internal(error)),
            _ => Ok(()),
        }
    }
}

// ── Environment variables' names ────────────────────────────────────

/// `reservedEnvironmentVariableProblem(name) !== null`.
fn reserved_variable(name: &str) -> bool {
    let upper = name.to_uppercase();
    let backend = [
        "ANTHROPIC_API_KEY",
        "CODEX_HOME",
        "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
        "CLAUDE_CODE_FORK_SUBAGENT",
        "CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING",
    ];
    ["PATH", "HOME"].contains(&upper.as_str())
        || upper.starts_with("EO_")
        || backend.contains(&upper.as_str())
}

// ── localeCompare ───────────────────────────────────────────────────
//
// `a.localeCompare(b)` in V8's default locale, as `rust/context-rs` approximates it (and
// `pipelines.rs` copies it): the ICU root collation (non-ignorable punctuation; letters by base,
// then accents, then case) for Latin, Greek, kana, Han, digits, ASCII punctuation and emoji.

/// Accented letters and the base and combining mark they decompose to (NFD), per mark.
const COMPOSED: [(char, &str, &str); 8] = [
    ('\u{300}', "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    (
        '\u{301}',
        "AEIOUYaeiouyΑΕΗΙΟΥΩαεηιουω",
        "ÁÉÍÓÚÝáéíóúýΆΈΉΊΌΎΏάέήίόύώ",
    ),
    ('\u{302}', "AEIOUaeiou", "ÂÊÎÔÛâêîôû"),
    ('\u{303}', "ANOano", "ÃÑÕãñõ"),
    ('\u{307}', "I", "İ"),
    ('\u{308}', "AEIOUaeiouyΙΥιυ", "ÄËÏÖÜäëïöüÿΪΫϊϋ"),
    ('\u{30A}', "Aa", "Åå"),
    ('\u{327}', "Cc", "Çç"),
];
/// Whitespace, then punctuation and ASCII symbols, in CLDR root order.
const VARIABLE: &str = "\t\n\u{b}\u{c}\r\u{85} \u{a0}_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~";
/// The combining marks whose secondary order is not their code point order.
const MARKS: &str = "\u{301}\u{300}\u{306}\u{302}\u{30C}\u{30A}\u{308}\u{30B}\u{303}\u{307}";
const COMMON: u32 = 5;

/// A position in one of the tables above, which are far shorter than `u32::MAX`.
fn rank(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}

/// The collation elements of one character, as `[primary, secondary, tertiary]`.
fn weights(c: char, out: &mut Vec<[u32; 3]>) {
    let cp = u32::from(c);
    if matches!(cp, 0..=8 | 0xE..=0x1F | 0x7F..=0x84 | 0x86..=0x9F | 0x200B..=0x200F | 0x2060..=0x2064 | 0xFEFF)
    {
        return; // ignorable: controls and format characters, the byte order mark among them
    }
    if (0x300..=0x36F).contains(&cp) {
        let order = MARKS
            .chars()
            .position(|m| m == c)
            .map_or(0x40 + cp - 0x300, |i| 0x20 + rank(i));
        out.push([0, order, COMMON]);
        return;
    }
    for (mark, bases, composed) in if c.is_ascii() { &[][..] } else { &COMPOSED } {
        if let Some(i) = composed.chars().position(|x| x == c) {
            weights(bases.chars().nth(i).unwrap_or(c), out);
            weights(*mark, out);
            return;
        }
    }
    if c == 'ß' {
        out.extend([[0x30_0000 + 18 * 2, COMMON, COMMON + 2]; 2]);
        return;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let tertiary = match c {
        'ς' => COMMON + 2,
        _ if lower == c => COMMON,
        _ => COMMON + 1,
    };
    let lc = u32::from(lower);
    let primary = if lower.is_ascii_lowercase() {
        0x30_0000 + (lc - u32::from('a')) * 2
    } else if c.is_ascii_digit() {
        0x20_0000 + cp
    } else if let Some(i) = VARIABLE.chars().position(|x| x == c) {
        1 + rank(i)
    } else if c == '$' {
        0x1F_0000 // currency: after the other symbols
    } else if (0x3B1..=0x3C9).contains(&lc) {
        0x31_0000 + if lc == 0x3C2 { 0x3C3 } else { lc }
    } else if (0x3041..=0x3096).contains(&cp) || (0x30A1..=0x30F6).contains(&cp) {
        let kana = if cp >= 0x30A1 { cp - 0x60 } else { cp };
        out.push([
            0x32_0000 + kana,
            COMMON,
            if cp >= 0x30A1 { COMMON + 1 } else { COMMON },
        ]);
        return;
    } else if c.is_alphanumeric() {
        0x40_0000 + lc
    } else {
        0x1000 + cp // other symbols, emoji among them: after punctuation, before digits
    };
    out.push([primary, COMMON, tertiary]);
}

pub(crate) fn collate(a: &str, b: &str) -> Ordering {
    let plain = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    if plain(a) && plain(b) {
        return a.cmp(b); // digits, then letters, with nothing at the lower levels
    }
    let elements = |s: &str| {
        let mut out = Vec::new();
        s.chars().for_each(|c| weights(c, &mut out));
        out
    };
    let (x, y) = (elements(a), elements(b));
    for level in 0..3 {
        let order = x
            .iter()
            .map(|w| w[level])
            .filter(|&w| w != 0)
            .cmp(y.iter().map(|w| w[level]).filter(|&w| w != 0));
        if order.is_ne() {
            return order;
        }
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vouches_for_a_url_only_where_it_is_sure() {
        for (url, parses) in [
            ("https://mcp.example.com/sse", Some(true)),
            (" https://mcp.example.com ", Some(true)),
            ("HTTP://Example.COM.:8080?x#y", Some(true)),
            ("http://127.0.0.1:3000", Some(true)),
            ("http://10.0.0.1:/x", Some(true)),
            ("https://example.com:65535", Some(true)),
            ("https://example.com:00080", Some(true)),
            ("mailto:someone@example.com", Some(true)),
            ("foo:", Some(true)),
            ("foo:/path", Some(true)),
            ("", Some(false)),
            ("not a url", Some(false)),
            ("1http://x", Some(false)),
            ("example.com", Some(false)),
            ("https://example.com:65536", Some(false)),
            ("http://example.com:http/sse", Some(false)),
            ("http://bücher.example:99999", Some(false)),
            ("http://", Some(false)),
            ("http://:80", Some(false)),
            ("http://bücher.example", None),
            ("http://xn--bcher-kva.example", None),
            ("http://user@example.com", None),
            ("http://[::1]/", None),
            ("http://1.2.3", None),
            ("http://a.0x", None),
            ("http://256.1.1.1", None),
            ("http://exa mple.com", None),
            ("http:example.com", None),
            ("http:///example.com", None),
            ("file:///tmp/x", None),
            ("foo://host", None),
            ("https://exa\tmple.com", None),
        ] {
            assert_eq!(url_parses(url), parses, "{url:?}");
        }
    }

    #[test]
    fn orders_labels_as_locale_compare_does() {
        let mut names = vec![
            "beta",
            "Beta",
            "alpha",
            "_under",
            "10 things",
            "2 things",
            "Zeta",
        ];
        names.sort_by(|a, b| collate(a, b));
        assert_eq!(
            names,
            [
                "_under",
                "10 things",
                "2 things",
                "alpha",
                "beta",
                "Beta",
                "Zeta"
            ]
        );
    }

    #[test]
    fn reads_a_policy_as_its_schema_does() {
        let stdio = json!({ "transport": "stdio", "command": "x", "args": [] });
        let remote = |url: &str| json!({ "transport": "http", "url": url, "headers": {}, "auth": { "kind": "none" } });
        let ids = |policy: Policy| match policy {
            Policy::Servers(servers) => {
                Some(servers.into_iter().map(|(id, _)| id).collect::<Vec<_>>())
            }
            Policy::Unknown(_) => None,
        };
        let one =
            |config: Value| json!({ "mcpServers": [{ "id": "a", "name": "a", "config": config }] });
        assert_eq!(ids(parse_policy(&one(stdio))), Some(vec!["a".to_owned()]));
        assert_eq!(ids(parse_policy(&one(remote("not a url")))), Some(vec![]));
        assert_eq!(
            ids(parse_policy(&one(remote("http://bücher.example")))),
            None
        );
        assert_eq!(
            ids(parse_policy(&json!({ "mcpServers": null }))),
            Some(vec![])
        );
        assert_eq!(ids(parse_policy(&json!([]))), Some(vec![]));
    }

    #[test]
    fn orders_a_records_keys_as_javascript_does() {
        let fields: Map<String, Value> =
            serde_json::from_str(r#"{"b":1,"10":2,"a":3,"2":4,"01":5,"4294967295":6}"#)
                .unwrap_or_default();
        let keys: Vec<&str> = js_key_order(&fields)
            .into_iter()
            .map(|(key, _)| key.as_str())
            .collect();
        assert_eq!(keys, ["2", "10", "b", "a", "01", "4294967295"]);
    }
}
