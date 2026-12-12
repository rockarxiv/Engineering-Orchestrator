//! `codewiki/provider.ts` (EO-141): the first implementation of the index's port, CodeWiki
//! behind it and nothing of CodeWiki in front of it (rust/W8.md P3b).
//!
//! `run.rs` runs things and `hooks.rs` keeps the indexer's git hooks out of the repository;
//! this file decides what to run and what the result amounts to: that a build is two commands,
//! that an exit status is not evidence of an index (invariant 5: every path that reports a
//! build re-reads the index first), that a sync's summary is worth reading. What the tool
//! printed is read by the gated ports of `output.ts` and `fileMatch.ts`
//! (`desktop-packs-developer-repositoryintelligence-codewiki-rs`), and never repeated: every
//! sentence here is composed of paths EO built, counts EO computed and `explainOutput`'s
//! classification of a diagnostic.
//!
//! Nothing here throws for an outcome. A missing binary, a non-zero exit, a hang and output EO
//! cannot read are ordinary answers with a sentence attached, because repository intelligence
//! degrades rather than blocks.

pub mod hooks;
pub mod run;

use std::path::Path;

use desktop_packs_developer_repositoryintelligence_codewiki_rs::port as output;
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use serde_json::{Value, json};

use self::run::{RunRequest, RunResult, Status};
use super::binary::{self, Resolved};
use super::service::{INDEX_DIRECTORY, Target};
use crate::workspace::git::{self, code_span};

/// `INDEX_DATABASE`: the file whose existence means a build got as far as creating an index.
const INDEX_DATABASE: &str = "codewiki.db";
/// `REPOSITORY_QUERY_SERVER_NAME` (`REPOSITORY_MCP_SERVER_NAME`): `repo`.
pub const QUERY_SERVER_NAME: &str = "repo";
/// `LOOKUP_TIMEOUT_MS`: how long one index lookup may take before EO stops waiting for it.
const LOOKUP_TIMEOUT_MS: u64 = 1_500;
/// `LOOKUP_LIMIT`.
const LOOKUP_LIMIT: u32 = 25;

/// `CODEWIKI_ANSWERS`: the calls this implementation would rather an agent made than a broad
/// search (EO-165), by bare name; qualifying them is each backend's business (EO-198).
pub fn answers() -> Value {
    json!({
        "symbol": "codewiki_search",
        "area": "codewiki_context",
        "reach": ["codewiki_callers", "codewiki_impact"],
        "files": "codewiki_files",
    })
}

/// `RepositoryIndexProbe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub present: bool,
    pub index_path: String,
    pub provider_version: Option<String>,
    pub indexed_commit_sha: Option<String>,
    pub unavailable_reason: Option<String>,
}

/// `Verification`: a probe, and the account of it for whoever asked for a build where nothing
/// is there to query.
struct Verification {
    probe: Probe,
    /// `Some` exactly where `probe.present` is false.
    problem: Option<String>,
}

/// `RepositoryIndexBuild`, where it succeeded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub index_path: String,
    pub provider_version: Option<String>,
    pub indexed_commit_sha: Option<String>,
    pub duration_ms: i64,
    pub changed_file_count: Option<i64>,
    pub index_size_bytes: Option<u64>,
}

/// `RepositoryIndexBuild`: the build, or the reason.
pub type Build = Result<Built, String>;

/// What a probe of a ready row is asked: one of the questions `knows` answers (EO-173).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    Symbol(String),
    File(String),
}

/// `createCodeWikiProvider(deps)`: the provider over the binary EO's cache holds, or over none.
pub struct Provider<'a> {
    /// `codeWikiExecutable(deps.binary)`.
    pub executable: Resolved,
    /// Aborted when whoever asked for this work has stopped wanting it (EO-149).
    pub signal: Option<AbortSignal>,
    /// `deps.now`: the clock a build's duration is read off.
    pub now: &'a dyn Fn() -> i64,
}

/// `directorySizeBytes(path)`: what `stat` says of every file under a directory, or none where
/// it could not be told.
fn directory_size_bytes(path: &Path) -> Option<u64> {
    let mut total = 0u64;
    for entry in std::fs::read_dir(path).ok()? {
        let entry = entry.ok()?;
        let kind = entry.file_type().ok()?;
        if kind.is_dir() {
            total += directory_size_bytes(&entry.path())?;
        } else if kind.is_file() {
            total += std::fs::metadata(entry.path()).ok()?.len();
        }
    }
    Some(total)
}

/// `unusableTarget(target)`: the refusal of a target that names no checkout.
fn unusable_target(target: &Target) -> Option<String> {
    let path = &target.workspace_path;
    if eo_core::ported::js_trim(path).is_empty() || !Path::new(path).is_absolute() {
        return Some(
            "EO was not given an absolute path to a checkout, so it did nothing to the repository index."
                .to_owned(),
        );
    }
    None
}

/// `indexPathFor(target)`.
pub fn index_path_for(target: &Target) -> String {
    git::join(&[&target.workspace_path, INDEX_DIRECTORY])
}

fn index_database_for(target: &Target) -> String {
    git::join(&[&index_path_for(target), INDEX_DATABASE])
}

fn explain(result: &RunResult) -> String {
    output::explain_output(result.stdout.clone(), result.stderr.clone()).unwrap_or_default()
}

fn problem_of(result: &RunResult) -> &str {
    result
        .problem
        .as_deref()
        .unwrap_or("CodeWiki did not say what went wrong.")
}

/// `refusal(what, result)`: why a command failed, in two sentences EO wrote.
fn refusal(what: &str, result: &RunResult) -> String {
    format!(
        "EO could not {what} the repository index: {} {}",
        problem_of(result),
        explain(result)
    )
}

impl Provider<'_> {
    /// The provider's id, as `repository_indexes.provider` holds it.
    pub const ID: &'static str = super::service::PROVIDER_ID;

    /// The binary, where there is one.
    fn binary(&self) -> Option<&Path> {
        match &self.executable {
            Resolved::Cached(path) => Some(path),
            Resolved::Absent { .. } => None,
        }
    }

    /// `executable.reason`.
    fn absent_reason(&self) -> Option<&str> {
        match &self.executable {
            Resolved::Absent { reason, .. } => Some(reason),
            Resolved::Cached(_) => None,
        }
    }

    /// `run(request)` (`runCodeWiki`): unavailable where no binary was resolved.
    async fn run(
        &self,
        args: Vec<String>,
        cwd: &str,
        timeout_ms: Option<u64>,
        env: &[(String, String)],
    ) -> RunResult {
        let Some(binary) = self.binary() else {
            return RunResult::unavailable(
                self.absent_reason()
                    .unwrap_or("EO could not find a CodeWiki binary to run.")
                    .to_owned(),
            );
        };
        run::run(
            binary,
            RunRequest {
                args,
                cwd,
                signal: self.signal.as_ref(),
                timeout_ms,
                env,
            },
        )
        .await
    }

    /// `invoke(target, args, env)`: every command carries `--path <root>`.
    async fn invoke(&self, target: &Target, args: &[&str], env: &[(String, String)]) -> RunResult {
        let mut argv: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        argv.extend(["--path".to_owned(), target.workspace_path.clone()]);
        self.run(argv, &target.workspace_path, None, env).await
    }

    /// `headSha(workspacePath)`.
    async fn head_sha(workspace_path: &str) -> Option<String> {
        let head = git::run(&["rev-parse", "HEAD"], workspace_path)
            .await
            .ok()?;
        output::read_commit_sha(head)
            .ok()
            .and_then(|sha| sha.as_str().map(str::to_owned))
    }

    /// `verify(target)`: what EO can see for this target, asked of the index rather than
    /// inferred from a process.
    async fn verify(&self, target: &Target) -> Verification {
        let index_path = index_path_for(target);
        let absent = |provider_version: Option<String>,
                      unavailable_reason: Option<String>,
                      problem: String| Verification {
            probe: Probe {
                present: false,
                index_path: index_path.clone(),
                provider_version,
                indexed_commit_sha: None,
                unavailable_reason,
            },
            problem: Some(problem),
        };
        if self.binary().is_none() {
            let problem = self
                .absent_reason()
                .unwrap_or("EO could not find a CodeWiki binary on this machine.")
                .to_owned();
            return absent(None, Some(problem.clone()), problem);
        }
        // What EO downloaded is the version EO pinned, and resolution says so without spawning.
        let provider_version = Some(binary::VERSION.to_owned());
        if !Path::new(&index_database_for(target)).exists() {
            return absent(
                provider_version,
                None,
                format!(
                    "CodeWiki left no index at {}: there is no {INDEX_DATABASE} in it.",
                    code_span(&index_path)
                ),
            );
        }
        let result = self.invoke(target, &["status"], &[]).await;
        if !result.ok() {
            let problem = format!(
                "EO could not read the index at {}: {} {}",
                code_span(&index_path),
                problem_of(&result),
                explain(&result)
            );
            // A non-zero exit is the tool answering; a timeout, a cancellation or a binary
            // that would not start produced no answer at all.
            let unavailable = (result.status != Status::Exit).then(|| problem.clone());
            return absent(provider_version, unavailable, problem);
        }
        if output::read_index_report(result.stdout.clone()).is_ok_and(|report| report.is_null()) {
            let problem = format!(
                "EO could not read CodeWiki's description of the index at {}: {}",
                code_span(&index_path),
                explain(&result)
            );
            return absent(provider_version, Some(problem.clone()), problem);
        }
        Verification {
            probe: Probe {
                present: true,
                index_path,
                provider_version,
                indexed_commit_sha: Self::head_sha(&target.workspace_path).await,
                unavailable_reason: None,
            },
            problem: None,
        }
    }

    /// `getStatus(target)`: the port's probe.
    pub async fn get_status(&self, target: &Target) -> Probe {
        self.verify(target).await.probe
    }

    /// `confirm(target, measured)`: a command that finished turned into a build that
    /// succeeded, or refused (invariant 5).
    async fn confirm(
        &self,
        target: &Target,
        duration_ms: i64,
        changed_file_count: Option<i64>,
    ) -> Build {
        let verified = self.verify(target).await;
        if let Some(problem) = verified.problem {
            return Err(problem);
        }
        let index_size_bytes = directory_size_bytes(Path::new(&verified.probe.index_path));
        Ok(Built {
            index_path: verified.probe.index_path,
            provider_version: verified.probe.provider_version,
            indexed_commit_sha: verified.probe.indexed_commit_sha,
            duration_ms,
            changed_file_count,
            index_size_bytes,
        })
    }

    /// `initialize(target)`: an index built for a checkout that has none, as two commands with
    /// the indexer's hooks contained.
    pub async fn initialize(&self, target: &Target) -> Build {
        if let Some(refused) = unusable_target(target) {
            return Err(refused);
        }
        let started = (self.now)();
        let containment = hooks::contain_hooks(&target.workspace_path).await;
        let failed = {
            let created = self
                .invoke(target, &["init", "--no-index"], &containment.env)
                .await;
            if created.ok() {
                let built = self.invoke(target, &["index"], &containment.env).await;
                (!built.ok()).then(|| refusal("build", &built))
            } else {
                Some(refusal("create", &created))
            }
        };
        let escape = hooks::describe_hook_escape(&containment.release());
        let duration_ms = (self.now)() - started;
        // The containment's failure first: a build that wrote into somebody's repository is the
        // sentence they have to read.
        if let Some(escape) = escape {
            return Err(escape);
        }
        if let Some(failed) = failed {
            return Err(failed);
        }
        self.confirm(target, duration_ms, None).await
    }

    /// `sync(target)`: an existing index brought up to date with the working tree.
    pub async fn sync(&self, target: &Target) -> Build {
        if let Some(refused) = unusable_target(target) {
            return Err(refused);
        }
        let started = (self.now)();
        let containment = hooks::contain_hooks(&target.workspace_path).await;
        let result = self.invoke(target, &["sync"], &containment.env).await;
        let escape = hooks::describe_hook_escape(&containment.release());
        // Measured around the command alone, not the verification that follows.
        let duration_ms = (self.now)() - started;
        if let Some(escape) = escape {
            return Err(escape);
        }
        if !result.ok() {
            return Err(refusal("update", &result));
        }
        let report = output::read_sync_report(result.stdout.clone()).unwrap_or(Value::Null);
        if report.is_null() {
            return Err(format!(
                "EO could not read what CodeWiki's sync did to the index at {}: {}",
                code_span(&index_path_for(target)),
                explain(&result)
            ));
        }
        self.confirm(target, duration_ms, report["changedFileCount"].as_i64())
            .await
    }

    /// `ensureReady(target)`: built if there is none, updated if there is.
    pub async fn ensure_ready(&self, target: &Target) -> Build {
        if self.verify(target).await.probe.present {
            self.sync(target).await
        } else {
            self.initialize(target).await
        }
    }

    /// `rebuild(target)`: the index thrown away and built again.
    pub async fn rebuild(&self, target: &Target) -> Build {
        self.remove(target)?;
        self.initialize(target).await
    }

    /// `remove(target)`: the index deleted from disk; a target with none is removed
    /// successfully.
    pub fn remove(&self, target: &Target) -> Result<(), String> {
        if let Some(refused) = unusable_target(target) {
            return Err(refused);
        }
        let index_path = index_path_for(target);
        // `rmSync(path, { recursive: true, force: true })` removes a file as readily.
        let removed = if Path::new(&index_path).is_dir() {
            std::fs::remove_dir_all(&index_path)
        } else {
            std::fs::remove_file(&index_path)
        };
        match removed {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!(
                "EO could not delete the repository index at {}: {}",
                code_span(&index_path),
                code_span(&git::node_fs_message(&error, "rm", &index_path))
            )),
        }
    }

    /// `getAgentMcpConfig(target)`: how an agent dispatched against this checkout queries the
    /// index, or none where it cannot. `knows` is a flag here, as the link carries it: the way
    /// of asking is [`ask_index`], bound to the target by whoever lends the server.
    pub fn agent_mcp_config(&self, target: &Target) -> Option<Value> {
        if unusable_target(target).is_some() {
            return None;
        }
        let binary = self.binary()?;
        if !Path::new(&index_database_for(target)).exists() {
            return None;
        }
        Some(json!({
            "name": QUERY_SERVER_NAME,
            "command": binary.to_string_lossy(),
            "args": ["serve", "--mcp", "--path", target.workspace_path, "--no-watch"],
            "env": {},
            "answers": answers(),
            "knows": true,
        }))
    }

    /// `askIndex(target, question)`: what the index holds that a broad search was about to
    /// look for (EO-173), as `{ name, path }` hits with checkout-relative paths. Every failure
    /// is the empty answer.
    pub async fn ask_index(&self, target: &Target, question: &Question) -> Vec<(String, String)> {
        if unusable_target(target).is_some() {
            return Vec::new();
        }
        let mut args: Vec<String> = match question {
            Question::Symbol(name) => vec![
                "query".to_owned(),
                name.clone(),
                "--limit".to_owned(),
                LOOKUP_LIMIT.to_string(),
            ],
            Question::File(_) => vec!["files".to_owned()],
        };
        args.extend(["--path".to_owned(), target.workspace_path.clone()]);
        let result = self
            .run(args, &target.workspace_path, Some(LOOKUP_TIMEOUT_MS), &[])
            .await;
        if !result.ok() {
            return Vec::new();
        }
        let listing = match question {
            Question::Symbol(_) => output::read_symbol_listing(result.stdout),
            Question::File(_) => output::read_file_listing(result.stdout),
        };
        let Ok(Value::Array(listing)) = listing else {
            return Vec::new();
        };
        let mut held = Vec::new();
        for entry in &listing {
            let Some(path) = inside_checkout(target, entry["path"].as_str().unwrap_or_default())
            else {
                continue;
            };
            match question {
                Question::File(pattern) => {
                    if output::matches_file_pattern(path.clone(), pattern.clone()) == Ok(true) {
                        // A file is held under its path, the only name a pattern is compared to.
                        held.push((path.clone(), path));
                    }
                }
                Question::Symbol(_) => {
                    held.push((entry["name"].as_str().unwrap_or_default().to_owned(), path));
                }
            }
        }
        held
    }
}

/// `insideCheckout(target, path)`: a path the index answered with as a path inside this
/// checkout, or none where it is not one, or is the index's own directory.
fn inside_checkout(target: &Target, path: &str) -> Option<String> {
    let root = target.workspace_path.trim_end_matches(['\\', '/']);
    if root.is_empty() {
        return None;
    }
    let rest = path.strip_prefix(root)?;
    let rest = rest.strip_prefix('/').or_else(|| rest.strip_prefix('\\'))?;
    let relative = rest.replace('\\', "/");
    let relative = relative.trim_start_matches('/');
    if relative.is_empty()
        || relative == INDEX_DIRECTORY
        || relative.starts_with(&format!("{INDEX_DIRECTORY}/"))
    {
        return None;
    }
    Some(relative.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: &str) -> Target {
        Target {
            workspace_id: "w".to_owned(),
            item_id: None,
            workspace_path: path.to_owned(),
        }
    }

    #[test]
    fn a_path_outside_the_checkout_or_in_the_index_is_not_held() {
        let checkout = target("/work/shop/");
        assert_eq!(
            inside_checkout(&checkout, "/work/shop/src/a.ts"),
            Some("src/a.ts".to_owned())
        );
        assert_eq!(inside_checkout(&checkout, "/work/shopping/a.ts"), None);
        assert_eq!(inside_checkout(&checkout, "/work/shop/.codewiki/x"), None);
        assert_eq!(inside_checkout(&checkout, "/work/shop/.codewiki"), None);
        assert_eq!(inside_checkout(&checkout, "/work/shop/"), None);
        assert_eq!(inside_checkout(&target("/"), "/a.ts"), None);
    }

    #[test]
    fn a_relative_target_is_refused_before_anything_acts_on_it() {
        assert!(unusable_target(&target("shop")).is_some());
        assert!(unusable_target(&target("  ")).is_some());
        assert!(unusable_target(&target("/work/shop")).is_none());
    }
}
