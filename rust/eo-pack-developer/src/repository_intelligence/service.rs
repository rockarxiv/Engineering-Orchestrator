//! `repositoryIntelligence/service.ts` (EO-145) and `composition.ts`'s runtime, on a machine
//! where the configured implementation has no binary to run.
//!
//! The service owns the row: which target has an index, what state it is in, and which changes
//! of state the transition table (`transitions.ts`, the gated port) allows. The provider owns a
//! directory and a tool. Here the provider is CodeWiki's as it answers with no binary resolved
//! (`codewiki/provider.ts`'s `verify` before it runs anything): every probe is "not present,
//! nothing to vouch for, and here is why", read from the filesystem and the catalogue alone. A
//! caller that finds a binary in the cache hands its whole call to Node's pack instead, which
//! runs it (rust/W8.md P3b); nothing here starts a process.

use std::path::Path;

use eo_core::core::store::{Outcome, Store};
use serde_json::{Value, json};

use super::binary::{self, Resolved};
use super::codewiki::{Build, Built, Provider};
use super::gate;
use super::rows::{self, Patch};
use crate::workspace::git;

/// `CODEWIKI_PROVIDER_ID`.
pub const PROVIDER_ID: &str = "codewiki";
/// `CODEWIKI_INDEX_DIRECTORY`.
pub const INDEX_DIRECTORY: &str = ".codewiki";
/// `REPOSITORY_INDEX_QUERYABLE`.
pub const QUERYABLE: &str = "ready";
/// What `setStatus` and `ensureIndexed` say when the row is not there.
const NO_ROW: &str = "EO has no index recorded for this workspace.";

/// `RepositoryIndexTarget`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub workspace_id: String,
    pub item_id: Option<String>,
    pub workspace_path: String,
}

/// `repositoryIntelligenceFor(options)`'s answer, short of the service it would build: none where
/// the feature is off or the configured provider is not one this build has (both ordinary, and a
/// caller does the same thing either way); otherwise what the cache holds for it.
pub fn runtime(store: &Store, root: &Path) -> Outcome<Option<Resolved>> {
    let config = gate::read_on(store)?;
    if !config.enabled() || config.provider != json!(PROVIDER_ID) {
        return Ok(None);
    }
    Ok(Some(binary::resolve(root)))
}

/// The service over a provider with no binary: the reason the machine cannot index, which
/// every probe carries.
pub struct Service<'a> {
    pub store: &'a Store,
    /// `executable.reason`: why no binary was resolved.
    pub unavailable: &'a str,
}

/// `RepositoryIndexOutcome`: the row, or the reason.
pub type Outcome2 = Result<Value, String>;

impl Service<'_> {
    /// `indexPathFor(target)`.
    fn index_path(target: &Target) -> String {
        git::join(&[&target.workspace_path, INDEX_DIRECTORY])
    }

    /// `describe(target)`.
    pub fn describe(&self, target: &Target) -> Outcome<Option<Value>> {
        self.store.read(|connection| {
            rows::get(connection, &target.workspace_id, target.item_id.as_deref())
        })
    }

    /// `setStatus(target, to, patch)`.
    pub fn set_status(&self, target: &Target, to: &str, patch: &Patch) -> Outcome<Outcome2> {
        let Some(row) = self.describe(target)? else {
            return Ok(Err(NO_ROW.to_owned()));
        };
        let from = row["status"].clone();
        let legal = desktop_packs_developer_repositoryintelligence_rs::port::can_transition_index(
            from.clone(),
            json!(to),
        )
        .map_err(eo_core::core::store::Thrown)?;
        if !legal {
            let refused =
                desktop_packs_developer_repositoryintelligence_rs::port::refuse_index_transition(
                    from,
                    json!(to),
                )
                .map_err(eo_core::core::store::Thrown)?;
            return Ok(Err(refused));
        }
        let id = row["id"].as_str().unwrap_or_default().to_owned();
        Ok(match rows::set_status(self.store, &id, to, patch)? {
            Some(updated) => Ok(updated),
            None => Err(NO_ROW.to_owned()),
        })
    }

    /// `ensureRow(target)`: the row, or an empty note made at the path the probe names.
    fn ensure_row(&self, target: &Target) -> Outcome<Value> {
        if let Some(existing) = self.describe(target)? {
            return Ok(existing);
        }
        rows::record(
            self.store,
            &target.workspace_id,
            target.item_id.as_deref(),
            PROVIDER_ID,
            &Self::index_path(target),
            "not_indexed",
        )
    }

    /// `resolveStatus(target)`: a `ready` row probed against a provider that can see nothing, so
    /// moved to `stale` (nothing is present); any other status as it stands.
    pub fn resolve_status(&self, target: &Target) -> Outcome<String> {
        let Some(row) = self.describe(target)? else {
            return Ok("not_indexed".to_owned());
        };
        let status = row["status"].as_str().unwrap_or_default().to_owned();
        if status != QUERYABLE {
            return Ok(status);
        }
        // The probe: no binary, so no version to vouch for and no index present.
        Ok(match self.set_status(target, "stale", &Patch::default())? {
            Ok(moved) => moved["status"].as_str().unwrap_or_default().to_owned(),
            Err(_) => status,
        })
    }

    /// `agentMcpConfig(target)`: never a server here, though the status is reconciled first.
    pub fn agent_mcp_config(&self, target: &Target) -> Outcome<Option<Value>> {
        self.resolve_status(target)?;
        Ok(None)
    }

    /// `unavailableReason(target)`: the probe's account of why the implementation cannot answer.
    pub fn unavailable_reason(&self) -> String {
        self.unavailable.to_owned()
    }

    /// `recordUnavailable(target, reason)`.
    pub fn record_unavailable(&self, target: &Target, reason: &str) -> Outcome<Outcome2> {
        let row = self.ensure_row(target)?;
        let failed = Patch {
            error_message: Some(json!(reason)),
            ..Patch::default()
        };
        if row["status"] == "failed" {
            let id = row["id"].as_str().unwrap_or_default().to_owned();
            return Ok(
                match rows::set_status(self.store, &id, "failed", &failed)? {
                    Some(updated) => Ok(updated),
                    None => Err(reason.to_owned()),
                },
            );
        }
        self.set_status(target, "failed", &failed)
    }
}

/// `RepositoryIntelligenceService` over the provider that runs the indexer
/// (`createRepositoryIntelligenceService({ db, provider })`, rust/W8.md P3b): the row and its
/// transitions as [`Service`] keeps them, and everything that asks the provider first.
pub struct Indexer<'a> {
    pub store: &'a Store,
    pub provider: Provider<'a>,
}

impl Indexer<'_> {
    /// The row's half, which asks the provider nothing.
    fn rows(&self) -> Service<'_> {
        Service {
            store: self.store,
            unavailable: "",
        }
    }

    /// `describe(target)`.
    pub fn describe(&self, target: &Target) -> Outcome<Option<Value>> {
        self.rows().describe(target)
    }

    /// `setStatus(target, to, patch)`.
    pub fn set_status(&self, target: &Target, to: &str, patch: &Patch) -> Outcome<Outcome2> {
        self.rows().set_status(target, to, patch)
    }

    /// `ensureRow(target)`: the row, or an empty note made at the path the probe names.
    async fn ensure_row(&self, target: &Target) -> Outcome<Value> {
        if let Some(existing) = self.describe(target)? {
            return Ok(existing);
        }
        let probe = self.provider.get_status(target).await;
        rows::record(
            self.store,
            &target.workspace_id,
            target.item_id.as_deref(),
            Provider::ID,
            &probe.index_path,
            "not_indexed",
        )
    }

    /// `resolveStatus(target)`: a `ready` row reconciled against what the provider can see; one
    /// another provider built, one this version did not build, or one no longer there is moved
    /// to `stale`. Any other status as it stands.
    pub async fn resolve_status(&self, target: &Target) -> Outcome<String> {
        let Some(row) = self.describe(target)? else {
            return Ok("not_indexed".to_owned());
        };
        let status = row["status"].as_str().unwrap_or_default().to_owned();
        if status != QUERYABLE {
            return Ok(status);
        }
        let probe = self.provider.get_status(target).await;
        let foreign = row["provider"] != json!(Provider::ID);
        let skewed = probe
            .provider_version
            .as_deref()
            .is_some_and(|version| row["providerVersion"].as_str() != Some(version));
        if !foreign && !skewed && probe.present {
            return Ok(status);
        }
        Ok(match self.set_status(target, "stale", &Patch::default())? {
            Ok(moved) => moved["status"].as_str().unwrap_or_default().to_owned(),
            Err(_) => status,
        })
    }

    /// `recordSuccess(target, to, build, measured)`.
    fn record_success(&self, target: &Target, build: &Built, measured: bool) -> Outcome<Outcome2> {
        let text =
            |value: &Option<String>| value.as_deref().map_or(Value::Null, |text| json!(text));
        let patch = Patch {
            provider: Some(json!(Provider::ID)),
            index_path: Some(json!(build.index_path)),
            provider_version: Some(text(&build.provider_version)),
            indexed_commit_sha: Some(text(&build.indexed_commit_sha)),
            indexed_at: Some(json!(self.store.now())),
            error_message: Some(Value::Null),
            last_sync_duration_ms: measured.then(|| json!(build.duration_ms)),
            last_sync_changed_files: build
                .changed_file_count
                .filter(|_| measured)
                .map(|count| json!(count)),
            last_index_duration_ms: (!measured).then(|| json!(build.duration_ms)),
            index_size_bytes: build.index_size_bytes.map(|size| json!(size)),
        };
        self.set_status(target, QUERYABLE, &patch)
    }

    /// `run(target, inFlight, failedAs, work)`: the row claimed, the provider's work done, and
    /// what it amounted to written.
    async fn run(
        &self,
        target: &Target,
        in_flight: &str,
        failed_as: &str,
        work: impl Future<Output = Build>,
    ) -> Outcome<Outcome2> {
        if let Err(refused) = self.set_status(target, in_flight, &Patch::default())? {
            return Ok(Err(refused));
        }
        match work.await {
            Ok(build) => self.record_success(target, &build, in_flight == "updating"),
            Err(reason) => {
                let failed = Patch {
                    error_message: Some(json!(reason)),
                    ..Patch::default()
                };
                // Its own outcome unread, as the TypeScript leaves it: the reason is the answer.
                let _ = self.set_status(target, failed_as, &failed)?;
                Ok(Err(reason))
            }
        }
    }

    /// `ensureIndexed(target)`.
    pub async fn ensure_indexed(&self, target: &Target) -> Outcome<Outcome2> {
        self.ensure_row(target).await?;
        if self.resolve_status(target).await? == QUERYABLE {
            return Ok(match self.describe(target)? {
                Some(ready) => Ok(ready),
                None => Err(NO_ROW.to_owned()),
            });
        }
        self.run(
            target,
            "indexing",
            "failed",
            self.provider.ensure_ready(target),
        )
        .await
    }

    /// `sync(target)`.
    pub async fn sync(&self, target: &Target) -> Outcome<Outcome2> {
        self.resolve_status(target).await?;
        self.run(target, "updating", "stale", self.provider.sync(target))
            .await
    }

    /// `rebuild(target)`.
    pub async fn rebuild(&self, target: &Target) -> Outcome<Outcome2> {
        self.ensure_row(target).await?;
        self.run(target, "indexing", "failed", self.provider.rebuild(target))
            .await
    }

    /// `agentMcpConfig(target)`: the server for a queryable index, or none.
    pub async fn agent_mcp_config(&self, target: &Target) -> Outcome<Option<Value>> {
        if self.resolve_status(target).await? != QUERYABLE {
            return Ok(None);
        }
        Ok(self.provider.agent_mcp_config(target))
    }

    /// `unavailableReason(target)`: the probe's account of why the implementation cannot
    /// answer, or none on a machine that can run it.
    pub async fn unavailable_reason(&self, target: &Target) -> Option<String> {
        self.provider.get_status(target).await.unavailable_reason
    }

    /// `recordUnavailable(target, reason)`.
    pub async fn record_unavailable(&self, target: &Target, reason: &str) -> Outcome<Outcome2> {
        let row = self.ensure_row(target).await?;
        let failed = Patch {
            error_message: Some(json!(reason)),
            ..Patch::default()
        };
        if row["status"] == "failed" {
            let id = row["id"].as_str().unwrap_or_default().to_owned();
            return Ok(
                match rows::set_status(self.store, &id, "failed", &failed)? {
                    Some(updated) => Ok(updated),
                    None => Err(reason.to_owned()),
                },
            );
        }
        self.set_status(target, "failed", &failed)
    }
}

/// `sayable(reason, fallback)`: the first line, bounded, or the fallback.
pub fn sayable(reason: &str, fallback: &str) -> String {
    desktop_packs_developer_repositoryintelligence_rs::port::sayable(
        reason.to_owned(),
        fallback.to_owned(),
    )
    .ok()
    .and_then(|said| said.as_str().map(str::to_owned))
    .unwrap_or_else(|| fallback.to_owned())
}

/// `.replace(/[.\s]+$/, "")`: the trailing stop of a clause written to stand alone.
pub fn without_trailing_stop(text: &str) -> &str {
    text.trim_end_matches(|c: char| c == '.' || eo_core::ported::is_js_space(c))
}
