//! Workspaces and repositories, answered in Rust with the file-system and git checks the
//! backend makes (`src/ported/PORTING.md`), and the Jira token's presence read from the
//! keychain-encrypted credentials directory with the secret store `secrets.rs` ports.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]:
//!
//! - `workspaces:list` (`ipc/workspaceCommands.ts`, `listWorkspacesCommand`): every workspace,
//!   or a project's (`listWorkspaces`, `projectWorkspaceList`), each through `workspaceView`:
//!   its label, summary and item count, its configuration as its kind parses it
//!   (`parseWorkspaceConfig`), and its `problem` (`workspaceProblem`), which `stat`s a git
//!   workspace's checkout and the `.git` inside it (`repositoryReadProblem`) and a folder
//!   workspace's path (`folderPathProblem`) as `statSync` does: following links, any failure an
//!   absence, and `.git` found by `path.join`, which normalises the path first.
//! - `repositories:list` (`ipc/repositoryCommands.ts`, `listRepositoriesCommand`): every git
//!   workspace through `toView`, with its project's Jira binding (`JiraBindingConfigSchema`) and
//!   site (`jiraConfigView`), and `credentialsConfigured` as `hasToken` reads it:
//!   `<userData>/credentials/jira-<site id>.bin`, decrypted with the shell's keychain (an id that
//!   cannot name a file reads as no token, as `readToken` catches `fileFor`'s throw).
//! - `repositories:create` (`createRepositoryCommand`): the path asked of git first
//!   (`repositoryPathProblem`, `isGitRepo`: `git rev-parse --is-inside-work-tree` run in the
//!   path, with EO's own environment, as `git()` in `packs/developer/workspace/git.ts` runs it;
//!   an empty path runs it where EO runs, as Node's `execFile` does with `cwd: ""`), then the
//!   project it joins (`projectToJoin`), the key prefix and duplicate refusals, the workspace,
//!   and either `addWorkspaceToProject` or a project made for it (`createDefaultProject`, with
//!   its copy of the installation's item types, `copyItemTypesToProject`), the window moved to
//!   it and the seeded pipelines settled (`settleSeededPipelines`); then the items that
//!   predate every workspace adopted (`adoptProjectlessItems`). `config:changed` and
//!   `items:changed` when it answers ok.
//! - `repositories:update` (`updateRepositoryCommand`): the move asked of git and refused onto a
//!   checkout another repository holds, the reviewers normalised (`normaliseReviewers`), and
//!   the patch laid over the stored configuration (`updateWorkspace`). `config:changed` when ok.
//! - `workspaces:create` (`createWorkspaceCommand`): the git kind through
//!   `createRepositoryCommand` with its forge settings laid over after, every other kind on a
//!   project (`configProblem`, `createWorkspace`). `config:changed` and `items:changed` when ok.
//! - `workspaces:update` (`updateWorkspaceCommand`): the patch spread over the stored
//!   configuration as JavaScript spreads it, judged by its kind, and for the git kind handed to
//!   `updateRepositoryCommand`. `config:changed` when ok.
//!
//! Nothing here writes to a repository or a folder: git is only asked `rev-parse`.
//!
//! The TypeScript writes as separate autocommitted statements; here each write runs in one
//! transaction committed whether or not the body then throws, which leaves the same rows. Git is
//! asked before that transaction opens, as the TypeScript asks it before it writes.
//!
//! Handed back to the backend (`Writer::forward`), because the TypeScript answers them with
//! `String(error)` of an error whose words are zod's or V8's own: a `workspaces:create` of a
//! kind other than git whose project holds a workspace its kind's schema refuses (the throw
//! `projectWorkspaceList` makes inside the command's `try`, caught and answered as a problem),
//! and a `workspaces:update` whose patch is a string holding a character outside the Basic
//! Multilingual Plane (spread into the configuration as lone surrogates, which JSON here cannot
//! hold) on a kind whose schema keeps them; on git and folder, whose schemas drop them, it is
//! answered here (W8 LF-2). Nothing has been written when either is handed back.
//!
//! What the TypeScript throws outside those (a JSON column that is not JSON, a configuration or
//! a Jira binding its schema refuses, a view the response schema refuses, a patch that is not an
//! object given to the git kind) is answered as `super::answer` answers a throw.
//!
//! `workspaceView` and the disk checks are also what `pipelineSteps:list` answers its workspaces
//! with (`super::pipelines`).
//!
//! On Windows `path.join` is `path.win32.join`; the `.git` beside a checkout is found here with
//! the platform's own join there, which does not normalise `..` as Node's does.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use super::js;
use super::secrets::{OsCrypt, Secrets};
use super::store::Store;
use super::write::Writer;
use super::{expected, js_trim, object, received};
use crate::core::ids::Ids;
use crate::router::{Answer, Request, Router};

pub const CHANNELS: [&str; 6] = [
    "workspaces:list",
    "repositories:list",
    "workspaces:create",
    "workspaces:update",
    "repositories:create",
    "repositories:update",
];

/// `GIT_WORKTREE_KIND`, `FOLDER_KIND`, `SCRATCH_KIND` and `NONE_KIND`.
const GIT_WORKTREE_KIND: &str = "git-worktree";
const FOLDER_KIND: &str = "folder";
const SCRATCH_KIND: &str = "scratch";
const NONE_KIND: &str = "none";
/// `ACTIVE_PROJECT_KEY` (`ipc/repositoryCommands.ts`).
const ACTIVE_PROJECT_KEY: &str = "ui.activeProjectId";
/// `PREVIEW_PROJECT_KEY` (`gallery/commands.ts`).
const PREVIEW_PROJECT_KEY: &str = "gallery.previewProjectId";
/// `SUGGESTIONS_PIPELINE_NAME` (`packages/core/src/suggestions.ts`).
const SUGGESTIONS_PIPELINE_NAME: &str = "Pipeline changes";
/// The JSON columns drizzle parses on every `select()` of `pipelines`.
const PIPELINE_JSON: [&str; 8] = super::pipelines::PIPELINE_JSON;
/// `CHECK_TIMEOUT_BOUNDS`, every refusal of `CheckTimeoutMinutesSchema`.
const CHECK_TIMEOUT_BOUNDS: &str = "A check timeout is a whole number of minutes from 1 to 120.";
const CHECK_TIMEOUT_MINUTES: std::ops::RangeInclusive<f64> = 1.0..=120.0;
const DEFAULT_CHECK_TIMEOUT_MINUTES: f64 = 10.0;
/// `ExtraWritablePathSchema`'s two sentences.
const WRITABLE_EMPTY: &str = "An extra writable path cannot be empty.";
const WRITABLE_RELATIVE: &str = "An extra writable path must be absolute, such as /home/me/.local/share/pnpm/store: a relative one would mean wherever a turn started.";
const FORGE_KIND: &str = "Invalid option: expected one of \"github\"|\"gitlab\"";
const TOO_SMALL: &str = "Too small: expected string to have >=1 characters";
/// `Number.MAX_SAFE_INTEGER`, past which zod's `.int()` refuses a whole number.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
const NO_PROJECT: &str = "That project no longer exists.";
const NO_REPOSITORY: &str = "That repository no longer exists.";
const NO_WORKSPACE: &str = "That workspace no longer exists.";

pub fn register(
    router: Router,
    store: Arc<Store>,
    writer: Arc<Writer>,
    secrets: Arc<Secrets>,
) -> Router {
    let context = Arc::new(Context {
        store,
        writer,
        jira: Jira {
            crypt: OsCrypt::from_keychain(&secrets.keychain),
            directory: secrets.user_data.join("credentials"),
        },
    });
    let mut router = router;
    for channel in CHANNELS {
        let context = Arc::clone(&context);
        router = router.with(channel, move |request: Request| -> Answer {
            Arc::clone(&context).answer(request)
        });
    }
    router
}

// ---------------------------------------------------------------------------------------------
// Answers.

/// Why a handler did not answer: what the TypeScript throws, with words this does not
/// reproduce (zod's, V8's, SQLite's), answered as a packaged backend answers a throw.
pub(crate) struct Fault(pub(crate) String);

impl From<rusqlite::Error> for Fault {
    fn from(error: rusqlite::Error) -> Self {
        Self(error.to_string())
    }
}

pub(crate) type Out<T> = Result<T, Fault>;

fn internal<T>(what: impl Into<String>) -> Out<T> {
    Err(Fault(what.into()))
}

/// What a write decided.
enum Done {
    /// The command's answer, and whether it answered ok (which is when the handler pushes).
    Answer(Value, bool),
    /// Answered by the backend, nothing having been written.
    HandBack,
}

fn refusal(problem: impl Into<String>) -> Done {
    Done::Answer(json!({ "ok": false, "problem": problem.into() }), false)
}

/// The envelope `handleIpcRequest` puts an answer or a throw in.
fn envelope(channel: &str, answered: Out<Value>) -> Value {
    match answered {
        Ok(data) => super::ok(data),
        Err(Fault(detail)) => {
            eprintln!("[eo-shell] {channel} could not be answered: {detail}");
            json!({ "ok": false, "error": { "message": "Internal error" } })
        }
    }
}

struct Context {
    store: Arc<Store>,
    writer: Arc<Writer>,
    jira: Jira,
}

impl Context {
    fn answer(self: Arc<Self>, request: Request) -> Answer {
        let payload = request.payload.clone();
        let payload = payload.as_ref();
        match request.channel.as_str() {
            "workspaces:list" => match check_list_workspaces(payload) {
                Err(issues) => super::ready(super::refused(&request.channel, issues)),
                Ok(project) => super::ready(envelope(
                    &request.channel,
                    self.read(|c| list_workspaces(c, project.as_deref())),
                )),
            },
            "repositories:list" => match super::check_void(payload) {
                Err(issues) => super::ready(super::refused(&request.channel, issues)),
                Ok(()) => super::ready(envelope(
                    &request.channel,
                    self.read(|c| list_repositories(c, &self.jira)),
                )),
            },
            "repositories:create" => match check_create_repository(payload) {
                Err(issues) => super::ready(super::refused(&request.channel, issues)),
                Ok(input) => Box::pin(async move {
                    let done = self.create_repository(input).await;
                    self.finish(request, done, &["config:changed", "items:changed"])
                        .await
                }),
            },
            "repositories:update" => match check_update_repository(payload) {
                Err(issues) => super::ready(super::refused(&request.channel, issues)),
                Ok((id, patch)) => Box::pin(async move {
                    let done = self.update_repository(&id, patch, As::Repository).await;
                    self.finish(request, done, &["config:changed"]).await
                }),
            },
            "workspaces:create" => match check_create_workspace(payload) {
                Err(issues) => super::ready(super::refused(&request.channel, issues)),
                Ok(input) => Box::pin(async move {
                    let done = self.create_workspace(input).await;
                    self.finish(request, done, &["config:changed", "items:changed"])
                        .await
                }),
            },
            "workspaces:update" => match check_update_workspace(payload) {
                Err(issues) => super::ready(super::refused(&request.channel, issues)),
                Ok((id, patch)) => Box::pin(async move {
                    let done = self.update_workspace(&id, &patch).await;
                    self.finish(request, done, &["config:changed"]).await
                }),
            },
            other => {
                let message = format!("{other} is not a workspaces channel");
                super::ready(envelope(other, Err(Fault(message))))
            }
        }
    }

    /// A write's answer in its envelope, its pushes made when it answered ok, or the request
    /// handed to the backend.
    async fn finish(&self, request: Request, done: Out<Done>, pushes: &[&str]) -> Value {
        match done {
            Ok(Done::HandBack) => self.writer.forward(request).await,
            Ok(Done::Answer(data, answered_ok)) => {
                if answered_ok {
                    for channel in pushes {
                        self.writer.push(channel, json!({}));
                    }
                }
                super::ok(data)
            }
            Err(fault) => envelope(&request.channel, Err(fault)),
        }
    }

    fn read<T>(&self, body: impl FnOnce(&Connection) -> Out<T>) -> Out<T> {
        self.store
            .read(|connection| Ok(body(connection)))
            .map_err(Fault)?
    }

    /// One transaction, committed whether the body answers or throws: what it wrote before
    /// throwing stays written, as each autocommitted statement of the TypeScript's does.
    fn write<T>(&self, body: impl FnOnce(&Connection) -> Out<T>) -> Out<T> {
        self.writer
            .write(|transaction| Ok(body(transaction)))
            .map_err(Fault)?
    }

    /// `createRepositoryCommand`, through the handler.
    async fn create_repository(&self, input: NewRepository) -> Out<Done> {
        if let Some(problem) = repository_path_problem(&input.repo_path).await {
            return Ok(refusal(problem));
        }
        let now = self.writer.now();
        let ids: &dyn Ids = &*self.writer;
        let made = self.write(|c| create_repository_rows(c, ids, now, &input))?;
        let made = match made {
            Made::Refused(problem) => return Ok(refusal(problem)),
            Made::Made(made) => made,
        };
        let answer = self.read_written(|c| {
            let workspace = read_workspace(c, &made.workspace_id)?;
            let Some(workspace) = workspace.filter(|it| it.is(GIT_WORKTREE_KIND)) else {
                return internal("the repository just attached is not there");
            };
            Ok(json!({
                "ok": true,
                "repository": repository_view(c, &self.jira, &workspace)?,
                "adoptedItems": made.adopted,
                "project": made.project,
                "problem": null,
            }))
        })?;
        Ok(Done::Answer(answer, true))
    }

    /// A read made on the writer's connection, which sees what it has just committed.
    fn read_written<T>(&self, body: impl FnOnce(&Connection) -> Out<T>) -> Out<T> {
        self.write(body)
    }

    /// `createWorkspaceCommand`.
    async fn create_workspace(&self, input: NewWorkspace) -> Out<Done> {
        if input.kind != GIT_WORKTREE_KIND {
            let now = self.writer.now();
            let ids: &dyn Ids = &*self.writer;
            return self.write(|c| create_other_workspace(c, ids, now, &input));
        }
        let parsed = match parse_git(&input.config) {
            Ok(parsed) => parsed,
            Err(refused) => return Ok(refusal(refused.problem())),
        };
        let reviewers = match normalise_reviewers(parsed.get("forgeReviewers")) {
            Ok(reviewers) => reviewers,
            Err(problem) => return Ok(refusal(format!("{problem} Nothing was attached."))),
        };
        let field = |key: &str| parsed.get(key).cloned().unwrap_or(Value::Null);
        let string_of = |key: &str| field(key).as_str().map(str::to_owned);
        let repository = NewRepository {
            name: string_of("name").unwrap_or_default(),
            description: string_of("description"),
            repo_path: string_of("repoPath").unwrap_or_default(),
            project_id: input.project_id.clone(),
            key_prefix: input.key_prefix.clone().filter(|prefix| !prefix.is_empty()),
            base_branch: string_of("baseBranch").unwrap_or_default(),
            test_command: string_of("testCommand"),
            lint_command: string_of("lintCommand"),
            build_command: string_of("buildCommand"),
        };
        if let Some(problem) = repository_path_problem(&repository.repo_path).await {
            return Ok(refusal(problem));
        }
        let now = self.writer.now();
        let ids: &dyn Ids = &*self.writer;
        self.write(|c| {
            let made = match create_repository_rows(c, ids, now, &repository)? {
                Made::Refused(problem) => return Ok(refusal(problem)),
                Made::Made(made) => made,
            };
            // The forge settings, laid over the row the command just made.
            let mut patch = Map::new();
            for key in [
                "forgeOpenPr",
                "forgeKind",
                "forgeRemote",
                "forgeDraft",
                "forgeTemplatePath",
            ] {
                patch.insert(key.into(), field(key));
            }
            patch.insert(
                "forgeReviewers".into(),
                Value::Array(reviewers.into_iter().map(Value::String).collect()),
            );
            patch.insert("checkTimeoutMinutes".into(), field("checkTimeoutMinutes"));
            let updated = update_workspace_row(c, now, &made.workspace_id, &Value::Object(patch))?;
            let shown = read_workspace(c, &made.workspace_id)?.unwrap_or(updated);
            Ok(Done::Answer(
                json!({ "ok": true, "workspace": workspace_view(c, &shown)?, "problem": null }),
                true,
            ))
        })
    }

    /// `updateWorkspaceCommand`.
    async fn update_workspace(&self, id: &str, patch: &Value) -> Out<Done> {
        let now = self.writer.now();
        let started = self.write(|c| update_workspace_start(c, now, id, patch))?;
        match started {
            Started::Done(done) => Ok(done),
            Started::Git(patch) => self.update_repository(id, patch, As::Workspace).await,
        }
    }

    /// `updateRepositoryCommand`, answered as `repositories:update` answers or as
    /// `workspaces:update` reads the row back.
    async fn update_repository(&self, id: &str, patch: Map<String, Value>, shown: As) -> Out<Done> {
        let workspace = self
            .read_written(|c| Ok(read_workspace(c, id)?.filter(|it| it.is(GIT_WORKTREE_KIND))))?;
        let Some(workspace) = workspace else {
            return Ok(refusal(NO_REPOSITORY));
        };
        if let Some(Value::String(path)) = patch.get("repoPath")
            && let Some(problem) = repository_path_problem(path).await
        {
            return Ok(refusal(problem));
        }
        let now = self.writer.now();
        self.write(|c| update_repository_rows(c, now, &self.jira, &workspace, &patch, shown))
    }
}

/// Which view an updated repository is answered with.
#[derive(Clone, Copy)]
enum As {
    Repository,
    Workspace,
}

// ---------------------------------------------------------------------------------------------
// Payloads (`packages/core/src/ipc-schemas.ts`, in the order zod checks their keys).

/// `z.object({ projectId: z.string().nullable().optional() })`: the project, or every one.
fn check_list_workspaces(payload: Option<&Value>) -> Result<Option<String>, Vec<String>> {
    let fields = object(payload)?;
    match fields.get("projectId") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => Ok(Some(id.clone())),
        other => Err(vec![expected("string", other)]),
    }
}

/// `CreateRepositoryInputSchema`, as `createRepositoryCommand` reads it.
struct NewRepository {
    name: String,
    description: Option<String>,
    repo_path: String,
    project_id: Option<String>,
    key_prefix: Option<String>,
    base_branch: String,
    test_command: Option<String>,
    lint_command: Option<String>,
    build_command: Option<String>,
}

fn check_create_repository(payload: Option<&Value>) -> Result<NewRepository, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let name = nonempty(fields.get("name"), &mut issues);
    let description = nullable_string(fields.get("description"), &mut issues);
    let repo_path = nonempty(fields.get("repoPath"), &mut issues);
    let project_id = optional_string(fields.get("projectId"), &mut issues);
    let key_prefix = optional_string(fields.get("keyPrefix"), &mut issues);
    let base_branch = match fields.get("baseBranch") {
        None => Some("main".to_owned()),
        Some(Value::String(branch)) => Some(branch.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let test_command = nullable_string(fields.get("testCommand"), &mut issues);
    let lint_command = nullable_string(fields.get("lintCommand"), &mut issues);
    let build_command = nullable_string(fields.get("buildCommand"), &mut issues);
    if !issues.is_empty() {
        return Err(issues);
    }
    Ok(NewRepository {
        name: name.unwrap_or_default(),
        description: description.flatten(),
        repo_path: repo_path.unwrap_or_default(),
        project_id: project_id.flatten(),
        key_prefix: key_prefix.flatten(),
        base_branch: base_branch.unwrap_or_default(),
        test_command: test_command.flatten(),
        lint_command: lint_command.flatten(),
        build_command: build_command.flatten(),
    })
}

/// `UpdateRepositoryInputSchema`: the id, and the patch's keys that are present, as zod leaves
/// them (extra writable paths trimmed).
fn check_update_repository(
    payload: Option<&Value>,
) -> Result<(String, Map<String, Value>), Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let id = match fields.get("id") {
        Some(Value::String(id)) => Some(id.clone()),
        other => {
            issues.push(expected("string", other));
            None
        }
    };
    let mut patch = Map::new();
    let mut keep = |key: &str, value: Option<Value>| {
        if let Some(value) = value {
            patch.insert(key.to_owned(), value);
        }
    };
    let get = |key: &str| fields.get(key);
    keep(
        "name",
        get("name").and_then(|v| nonempty(Some(v), &mut issues).map(Value::String)),
    );
    keep(
        "description",
        optional_nullable(get("description"), &mut issues),
    );
    keep(
        "repoPath",
        get("repoPath").and_then(|v| nonempty(Some(v), &mut issues).map(Value::String)),
    );
    keep(
        "baseBranch",
        get("baseBranch").and_then(|v| match v {
            Value::String(_) => Some(v.clone()),
            other => {
                issues.push(expected("string", Some(other)));
                None
            }
        }),
    );
    for key in ["testCommand", "lintCommand", "buildCommand"] {
        keep(key, optional_nullable(get(key), &mut issues));
    }
    keep(
        "checkTimeoutMinutes",
        get("checkTimeoutMinutes").and_then(|v| check_timeout(v, &mut issues)),
    );
    keep(
        "forgeOpenPr",
        get("forgeOpenPr").and_then(|v| boolean(v, &mut issues)),
    );
    keep(
        "forgeKind",
        get("forgeKind").and_then(|v| match v {
            Value::Null => Some(Value::Null),
            Value::String(kind) if kind == "github" || kind == "gitlab" => Some(v.clone()),
            _ => {
                issues.push(FORGE_KIND.into());
                None
            }
        }),
    );
    keep(
        "forgeRemote",
        get("forgeRemote").and_then(|v| nonempty(Some(v), &mut issues).map(Value::String)),
    );
    keep(
        "forgeDraft",
        get("forgeDraft").and_then(|v| boolean(v, &mut issues)),
    );
    keep(
        "forgeTemplatePath",
        optional_nullable(get("forgeTemplatePath"), &mut issues),
    );
    keep(
        "forgeReviewers",
        get("forgeReviewers").and_then(|v| string_array(v, &mut issues)),
    );
    keep(
        "extraWritablePaths",
        get("extraWritablePaths").and_then(|v| writable_paths(v, &mut issues)),
    );
    match id {
        Some(id) if issues.is_empty() => Ok((id, patch)),
        _ => Err(issues),
    }
}

/// `CreateWorkspaceInputSchema`.
struct NewWorkspace {
    kind: String,
    project_id: Option<String>,
    key_prefix: Option<String>,
    config: Value,
}

fn check_create_workspace(payload: Option<&Value>) -> Result<NewWorkspace, Vec<String>> {
    let fields = object(payload)?;
    let mut issues = Vec::new();
    let kind = nonempty(fields.get("kind"), &mut issues);
    let project_id = nullable_string(fields.get("projectId"), &mut issues);
    let key_prefix = optional_string(fields.get("keyPrefix"), &mut issues);
    if !issues.is_empty() {
        return Err(issues);
    }
    Ok(NewWorkspace {
        kind: kind.unwrap_or_default(),
        project_id: project_id.flatten(),
        key_prefix: key_prefix.flatten(),
        config: fields.get("config").cloned().unwrap_or_else(|| json!({})),
    })
}

/// `UpdateWorkspaceInputSchema`.
fn check_update_workspace(payload: Option<&Value>) -> Result<(String, Value), Vec<String>> {
    let fields = object(payload)?;
    match fields.get("id") {
        Some(Value::String(id)) => Ok((
            id.clone(),
            fields.get("config").cloned().unwrap_or_else(|| json!({})),
        )),
        other => Err(vec![expected("string", other)]),
    }
}

/// `z.string().min(1)`. Zod still measures a value that is not a string where it has a length:
/// an array as one, anything else with a `length` key as an `unknown`.
fn nonempty(value: Option<&Value>, issues: &mut Vec<String>) -> Option<String> {
    match value {
        Some(Value::String(text)) if text.is_empty() => {
            issues.push(TOO_SMALL.into());
            None
        }
        Some(Value::String(text)) => Some(text.clone()),
        other => {
            issues.push(expected("string", other));
            if let Some(too_small) = measured(
                other,
                "Too small: expected array to have >=1 items",
                "Too small: expected unknown to be >=1",
            ) {
                issues.push(too_small);
            }
            None
        }
    }
}

/// The `.min(1)` zod still checks on a value that failed to be a string: an empty array, or
/// an object whose `length` is not at least one.
fn measured(value: Option<&Value>, array: &str, unknown: &str) -> Option<String> {
    match value {
        Some(Value::Array(items)) if items.is_empty() => Some(array.to_owned()),
        Some(Value::Object(fields)) => fields
            .get("length")
            .filter(|length| js::to_number(length) < 1.0 || js::to_number(length).is_nan())
            .map(|_| unknown.to_owned()),
        _ => None,
    }
}

/// `z.string().nullable()` with `.optional()` or `.default(null)`: absent, null, or a string.
fn nullable_string(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Option<String>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.string().optional()`.
fn optional_string(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Option<String>> {
    match value {
        None => Some(None),
        Some(Value::String(text)) => Some(Some(text.clone())),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

/// `z.string().nullable().optional()`, kept as the value when present.
fn optional_nullable(value: Option<&Value>, issues: &mut Vec<String>) -> Option<Value> {
    match value {
        None => None,
        Some(Value::Null | Value::String(_)) => value.cloned(),
        other => {
            issues.push(expected("string", other));
            None
        }
    }
}

fn boolean(value: &Value, issues: &mut Vec<String>) -> Option<Value> {
    match value {
        Value::Bool(_) => Some(value.clone()),
        other => {
            issues.push(expected("boolean", Some(other)));
            None
        }
    }
}

/// `CheckTimeoutMinutesSchema`: every refusal in the bounds' sentence, as many as zod makes.
fn check_timeout(value: &Value, issues: &mut Vec<String>) -> Option<Value> {
    let Some(minutes) = value.as_f64() else {
        issues.push(CHECK_TIMEOUT_BOUNDS.into());
        return None;
    };
    if minutes.fract() != 0.0 {
        issues.push(CHECK_TIMEOUT_BOUNDS.into());
        return None;
    }
    let before = issues.len();
    // `.int()` refuses a whole number past the safe integers, and then the bound does too.
    if minutes.abs() > MAX_SAFE {
        issues.push(CHECK_TIMEOUT_BOUNDS.into());
    }
    if minutes < *CHECK_TIMEOUT_MINUTES.start() || minutes > *CHECK_TIMEOUT_MINUTES.end() {
        issues.push(CHECK_TIMEOUT_BOUNDS.into());
    }
    (issues.len() == before).then(|| js::number(minutes))
}

/// `z.array(z.string())`.
fn string_array(value: &Value, issues: &mut Vec<String>) -> Option<Value> {
    let Value::Array(items) = value else {
        issues.push(expected("array", Some(value)));
        return None;
    };
    let before = issues.len();
    for item in items {
        if !item.is_string() {
            issues.push(expected("string", Some(item)));
        }
    }
    (issues.len() == before).then(|| value.clone())
}

/// `z.array(ExtraWritablePathSchema)`: each trimmed, not empty, and absolute.
fn writable_paths(value: &Value, issues: &mut Vec<String>) -> Option<Value> {
    let Value::Array(items) = value else {
        issues.push(expected("array", Some(value)));
        return None;
    };
    let before = issues.len();
    let mut paths = Vec::new();
    for item in items {
        issues.extend(writable_path_issues(item));
        if let Value::String(path) = item {
            paths.push(Value::String(js_trim(path).to_owned()));
        }
    }
    (issues.len() == before).then_some(Value::Array(paths))
}

/// What `ExtraWritablePathSchema` says of one value, in zod's order.
fn writable_path_issues(value: &Value) -> Vec<String> {
    let Value::String(path) = value else {
        let mut issues = vec![expected("string", Some(value))];
        issues.extend(measured(Some(value), WRITABLE_EMPTY, WRITABLE_EMPTY));
        return issues;
    };
    let path = js_trim(path);
    let mut issues = Vec::new();
    if path.is_empty() {
        issues.push(WRITABLE_EMPTY.to_owned());
    }
    if !is_absolute_host_path(path) {
        issues.push(WRITABLE_RELATIVE.to_owned());
    }
    issues
}

/// `isAbsoluteHostPath`.
fn is_absolute_host_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    path.starts_with('/') || drive || path.starts_with("\\\\")
}

// ---------------------------------------------------------------------------------------------
// Configurations (`parseWorkspaceConfig`, `@eo/core`'s schemas/workspaces.ts).

/// Why `GitWorkspaceConfigSchema` refused a configuration, as `configProblem` reads it: whether
/// a check timeout was among the issues, and the first issue about the extra writable paths.
struct GitRefusal {
    timeout: bool,
    writable: Option<String>,
}

impl GitRefusal {
    /// `configProblem`'s sentence for a git configuration its schema refuses.
    fn problem(&self) -> String {
        if self.timeout {
            return CHECK_TIMEOUT_BOUNDS.into();
        }
        if let Some(writable) = &self.writable {
            return writable.clone();
        }
        "A repository workspace needs a name and a path to a checkout on this machine.".into()
    }
}

/// `GitWorkspaceConfigSchema.safeParse`: the parsed configuration, keys in the schema's order,
/// defaults filled in and anything else dropped.
fn parse_git(raw: &Value) -> Result<Map<String, Value>, GitRefusal> {
    let mut refused = GitRefusal {
        timeout: false,
        writable: None,
    };
    let Some(fields) = raw.as_object() else {
        return Err(refused);
    };
    let mut failed = false;
    let mut out = Map::new();
    let mut put = |key: &str, value: Option<Value>, failed: &mut bool| match value {
        Some(value) => {
            out.insert(key.to_owned(), value);
        }
        None => *failed = true,
    };
    let string = |key: &str, default: Option<&str>| match fields.get(key) {
        Some(Value::String(text)) => Some(Value::String(text.clone())),
        None => default.map(|text| Value::String(text.to_owned())),
        Some(_) => None,
    };
    let nullable = |key: &str| match fields.get(key) {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::String(text)) => Some(Value::String(text.clone())),
        Some(_) => None,
    };
    let flag = |key: &str| match fields.get(key) {
        None => Some(Value::Bool(false)),
        Some(Value::Bool(flag)) => Some(Value::Bool(*flag)),
        Some(_) => None,
    };
    put("name", string("name", None), &mut failed);
    put("description", nullable("description"), &mut failed);
    put("repoPath", string("repoPath", None), &mut failed);
    put(
        "baseBranch",
        string("baseBranch", Some("main")),
        &mut failed,
    );
    put("testCommand", nullable("testCommand"), &mut failed);
    put("lintCommand", nullable("lintCommand"), &mut failed);
    put("buildCommand", nullable("buildCommand"), &mut failed);
    let timeout = match fields.get("checkTimeoutMinutes") {
        None => Some(js::number(DEFAULT_CHECK_TIMEOUT_MINUTES)),
        Some(value) => check_timeout(value, &mut Vec::new()),
    };
    refused.timeout = timeout.is_none();
    put("checkTimeoutMinutes", timeout, &mut failed);
    put("forgeOpenPr", flag("forgeOpenPr"), &mut failed);
    let kind = match fields.get("forgeKind") {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::String(kind)) if kind == "github" || kind == "gitlab" => {
            Some(Value::String(kind.clone()))
        }
        Some(_) => None,
    };
    put("forgeKind", kind, &mut failed);
    put(
        "forgeRemote",
        string("forgeRemote", Some("origin")),
        &mut failed,
    );
    put("forgeDraft", flag("forgeDraft"), &mut failed);
    put(
        "forgeTemplatePath",
        nullable("forgeTemplatePath"),
        &mut failed,
    );
    let reviewers = match fields.get("forgeReviewers") {
        None => Some(json!([])),
        Some(value) => string_array(value, &mut Vec::new()),
    };
    put("forgeReviewers", reviewers, &mut failed);
    let writable = match fields.get("extraWritablePaths") {
        None => Some(json!([])),
        Some(value) => {
            let mut issues = Vec::new();
            let paths = writable_paths(value, &mut issues);
            refused.writable = issues.into_iter().next();
            paths
        }
    };
    put("extraWritablePaths", writable, &mut failed);
    if failed { Err(refused) } else { Ok(out) }
}

/// `FolderWorkspaceConfigSchema.safeParse`.
fn parse_folder(raw: &Value) -> Option<Map<String, Value>> {
    let fields = raw.as_object()?;
    let path = fields.get("path").filter(|path| path.is_string())?.clone();
    let per_item = match fields.get("perItemSubfolder") {
        None => Value::Bool(false),
        Some(Value::Bool(flag)) => Value::Bool(*flag),
        Some(_) => return None,
    };
    let mut out = Map::new();
    out.insert("path".into(), path);
    out.insert("perItemSubfolder".into(), per_item);
    Some(out)
}

/// `parseWorkspaceConfig`: the kind's schema for git and folder (`None` where it throws), and
/// any other kind's object as it was, or `{}` for what is not one.
pub(crate) fn parse_config(kind: &Sql, raw: &Value) -> Option<Map<String, Value>> {
    match kind {
        Sql::Text(kind) if kind == GIT_WORKTREE_KIND => parse_git(raw).ok(),
        Sql::Text(kind) if kind == FOLDER_KIND => parse_folder(raw),
        _ => Some(raw.as_object().cloned().unwrap_or_default()),
    }
}

/// Whether `parseWorkspaceConfig` keeps the keys a kind's configuration does not name: every kind
/// but git and folder, whose schemas strip them.
fn keeps_unknown(kind: &Sql) -> bool {
    !matches!(kind, Sql::Text(kind) if kind == GIT_WORKTREE_KIND || kind == FOLDER_KIND)
}

/// `configProblem(kind, config)`: what is wrong with a configuration before anything is
/// written, or `None` for "go ahead".
fn config_problem(kind: &str, config: &Value) -> Option<String> {
    if kind == FOLDER_KIND {
        let Some(parsed) = parse_folder(config) else {
            return Some(
                "A folder workspace needs a path to a directory that already exists.".into(),
            );
        };
        return folder_path_problem(parsed.get("path").and_then(Value::as_str).unwrap_or(""));
    }
    if kind == GIT_WORKTREE_KIND {
        let parsed = match parse_git(config) {
            Ok(parsed) => parsed,
            Err(refused) => return Some(refused.problem()),
        };
        let blank =
            |key: &str| js_trim(parsed.get(key).and_then(Value::as_str).unwrap_or("")).is_empty();
        if blank("name") {
            return Some("A repository workspace needs a name — it is what the picker and the board call it.".into());
        }
        if blank("repoPath") {
            return Some(
                "A repository workspace needs a path to a checkout on this machine.".into(),
            );
        }
    }
    None
}

/// `normaliseReviewers`: trimmed, blanks and repeats dropped, and a handle with whitespace or
/// a comma inside it refused.
fn normalise_reviewers(entries: Option<&Value>) -> Result<Vec<String>, String> {
    let mut reviewers: Vec<String> = Vec::new();
    for entry in entries.and_then(Value::as_array).into_iter().flatten() {
        let handle = js_trim(entry.as_str().unwrap_or(""));
        if handle.is_empty() {
            continue;
        }
        if handle
            .chars()
            .any(|c| c == ',' || js_trim(&c.to_string()).is_empty())
        {
            return Err(format!(
                "\"{handle}\" is not a reviewer EO can ask for: a reviewer is one forge handle — a GitHub login, a GitHub org/team or a GitLab username — with no space or comma in it. Give each reviewer as its own entry."
            ));
        }
        if !reviewers.iter().any(|known| known == handle) {
            reviewers.push(handle.to_owned());
        }
    }
    Ok(reviewers)
}

/// `{ ...target, ...source }` for what `source` may be: an object's own keys, an array's or a
/// string's indices (JavaScript's, one per UTF-16 code unit), and nothing at all for anything
/// else. A character outside the Basic Multilingual Plane spreads into two lone surrogates, which
/// JSON here cannot hold: where the kind's schema keeps keys it does not name (`keeps_unknown`)
/// that is `None`; where it drops them (git, folder: [`parse_config`]), each half stands as `null`
/// until it is dropped, since nothing reads an index key on the way (W8 LF-2).
fn spread(
    target: &Map<String, Value>,
    source: &Value,
    keeps_unknown: bool,
) -> Option<Map<String, Value>> {
    let mut merged = target.clone();
    match source {
        Value::Object(fields) => {
            for (key, value) in fields {
                merged.insert(key.clone(), value.clone());
            }
        }
        Value::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                merged.insert(index.to_string(), value.clone());
            }
        }
        Value::String(text) => {
            if keeps_unknown && text.chars().any(|c| u32::from(c) > 0xFFFF) {
                return None;
            }
            for (index, unit) in text.encode_utf16().enumerate() {
                let value = char::from_u32(u32::from(unit))
                    .map_or(Value::Null, |c| Value::String(c.to_string()));
                merged.insert(index.to_string(), value);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
    Some(merged)
}

// ---------------------------------------------------------------------------------------------
// The disk (`db/repos/workspacesRepo.ts`, `ipc/repositoryCommands.ts`).

/// `statSync(path)`, which follows links: what is there, or `None` for any failure.
fn stat(path: &str) -> Option<std::fs::Metadata> {
    std::fs::metadata(path).ok()
}

/// `folderPathProblem`.
pub(crate) fn folder_path_problem(path: &str) -> Option<String> {
    if js_trim(path).is_empty() {
        return Some("A folder workspace needs a path, and this one is empty.".into());
    }
    match stat(path) {
        None => Some(format!(
            "{path} does not exist, so it cannot be a folder workspace. EO does not create it: a path that is not there is usually a typo, and a folder made to match one is a folder nobody will look in."
        )),
        Some(found) if !found.is_dir() => Some(format!(
            "{path} is not a directory, so it cannot be a folder workspace."
        )),
        Some(_) => None,
    }
}

/// `repositoryReadProblem`.
pub(crate) fn repository_read_problem(repo_path: &str) -> Option<String> {
    if js_trim(repo_path).is_empty() {
        return Some("A repository workspace needs a path, and this one is empty.".into());
    }
    match stat(repo_path) {
        None => {
            return Some(format!(
                "{repo_path} is not there any more. If the drive it is on is unmounted, mount it; if the checkout moved, point this workspace at where it went."
            ));
        }
        Some(found) if !found.is_dir() => {
            return Some(format!(
                "{repo_path} is not a directory any more, so EO cannot work in it."
            ));
        }
        Some(_) => {}
    }
    if stat(&path_join(repo_path, ".git")).is_none() {
        return Some(format!(
            "{repo_path} is still there but is no longer a git checkout — nothing inside it is called .git. EO clones nothing, so this has to be a repository that already exists."
        ));
    }
    None
}

/// `workspaceProblem`: the git kind's checkout and the folder kind's path, and nothing for any
/// other kind.
fn workspace_problem(workspace: &Workspace) -> Option<String> {
    let text = |key: &str| {
        workspace
            .config
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    if workspace.is(GIT_WORKTREE_KIND) {
        return repository_read_problem(text("repoPath"));
    }
    if workspace.is(FOLDER_KIND) {
        return folder_path_problem(text("path"));
    }
    None
}

/// `path.join(base, name)`: joined with `/` and normalised as Node's posix `normalize` does.
#[cfg(not(windows))]
fn path_join(base: &str, name: &str) -> String {
    let joined = if base.is_empty() {
        name.to_owned()
    } else {
        format!("{base}/{name}")
    };
    normalize(&joined)
}

#[cfg(windows)]
fn path_join(base: &str, name: &str) -> String {
    std::path::Path::new(base)
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// `path.posix.normalize`.
#[cfg(not(windows))]
fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let absolute = path.starts_with('/');
    let trailing = path.ends_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else if !absolute {
                    segments.push("..");
                }
            }
            other => segments.push(other),
        }
    }
    let mut normalised = segments.join("/");
    if normalised.is_empty() {
        if absolute {
            return "/".into();
        }
        return if trailing { "./".into() } else { ".".into() };
    }
    if trailing {
        normalised.push('/');
    }
    if absolute {
        format!("/{normalised}")
    } else {
        normalised
    }
}

/// `repositoryPathProblem`: `None` when git recognises the path.
pub(crate) async fn repository_path_problem(repo_path: &str) -> Option<String> {
    if is_git_repo(repo_path).await {
        return None;
    }
    Some(format!(
        "{repo_path} is not a git repository. EO works inside a checkout that already exists on this machine — it clones nothing — so this has to be a path git itself recognises. Check the path, or run `git init` there first."
    ))
}

/// `isGitRepo`: `git rev-parse --is-inside-work-tree` run in the path, with EO's environment,
/// answering `true`. A path git cannot be started in (missing, not a directory, holding a NUL)
/// is not one; an empty path is where EO runs, as `execFile` reads `cwd: ""`.
async fn is_git_repo(path: &str) -> bool {
    let mut command = tokio::process::Command::new("git");
    // `composeGitArgs`: long paths on Windows.
    #[cfg(windows)]
    command.args(["-c", "core.longpaths=true"]);
    command
        .args(["rev-parse", "--is-inside-work-tree"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // `windowsHide`.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    if !path.is_empty() {
        if path.contains('\0') {
            return false;
        }
        command.current_dir(path);
    }
    match command.output().await {
        Ok(output) => {
            output.status.success() && js_trim(&String::from_utf8_lossy(&output.stdout)) == "true"
        }
        Err(_) => false,
    }
}

/// The Jira credential store (`packs/developer/jira/credentials.ts`).
struct Jira {
    crypt: OsCrypt,
    directory: PathBuf,
}

impl Jira {
    /// `hasToken`: the site's file is there and decrypts. `readToken` builds the file's path
    /// inside its `try`, so an id that cannot name a file (`fileFor` throws) reads as no token.
    fn has_token(&self, owner: &Sql) -> Out<bool> {
        let Sql::Text(owner) = owner else {
            return internal("jira_connections.id: not text");
        };
        let plain = !owner.is_empty()
            && owner
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        if !plain {
            return Ok(false);
        }
        let Ok(encrypted) = std::fs::read(self.directory.join(format!("jira-{owner}.bin"))) else {
            return Ok(false);
        };
        Ok(self.crypt.decrypt_string(&encrypted).is_ok())
    }
}

// ---------------------------------------------------------------------------------------------
// Rows.

/// One `workspaces` row, as `toDomain` reads it: its configuration parsed by its kind.
pub(crate) struct Workspace {
    id: Sql,
    project_id: Sql,
    pub(crate) kind: Sql,
    config: Map<String, Value>,
    position: Sql,
}

impl Workspace {
    fn is(&self, kind: &str) -> bool {
        matches!(&self.kind, Sql::Text(it) if it == kind)
    }

    fn text(&self, key: &str) -> &str {
        self.config.get(key).and_then(Value::as_str).unwrap_or("")
    }
}

const WORKSPACE_COLUMNS: &str = "id, project_id, kind, config, position";

fn workspace_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<[Sql; 5]> {
    Ok([
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ])
}

fn workspace_of([id, project_id, kind, config, position]: [Sql; 5]) -> Out<Workspace> {
    let raw = json_column(&config, "workspaces.config")?;
    let Some(config) = parse_config(&kind, &raw) else {
        return internal("workspaces.config: refused by its kind's schema");
    };
    Ok(Workspace {
        id,
        project_id,
        kind,
        config,
        position,
    })
}

/// `getWorkspace`.
pub(crate) fn read_workspace(c: &Connection, id: &str) -> Out<Option<Workspace>> {
    let row = c
        .query_row(
            &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE id = ?1"),
            [id],
            workspace_from,
        )
        .optional()?;
    row.map(workspace_of).transpose()
}

/// `listWorkspaces`: oldest first.
fn list_workspace_rows(c: &Connection) -> Out<Vec<Workspace>> {
    let mut statement = c.prepare_cached(&format!(
        "SELECT {WORKSPACE_COLUMNS} FROM workspaces ORDER BY created_at ASC"
    ))?;
    let rows: Vec<[Sql; 5]> = statement
        .query_map([], workspace_from)?
        .collect::<rusqlite::Result<_>>()?;
    rows.into_iter().map(workspace_of).collect()
}

/// `listGitWorkspaces`: every workspace read, the git ones kept.
fn git_workspaces(c: &Connection) -> Out<Vec<Workspace>> {
    Ok(list_workspace_rows(c)?
        .into_iter()
        .filter(|workspace| workspace.is(GIT_WORKTREE_KIND))
        .collect())
}

/// `projectWorkspaceList`: by position, then id, each read as `getWorkspace` reads it.
pub(crate) fn project_workspace_list(c: &Connection, project_id: &str) -> Out<Vec<Workspace>> {
    let mut statement = c.prepare_cached(
        "SELECT id FROM workspaces WHERE project_id = ?1 ORDER BY position ASC, id ASC",
    )?;
    let ids: Vec<Sql> = statement
        .query_map([project_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut workspaces = Vec::new();
    for id in ids {
        let row = c
            .query_row(
                &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE id = ?1"),
                [&id],
                workspace_from,
            )
            .optional()?;
        if let Some(row) = row {
            workspaces.push(workspace_of(row)?);
        }
    }
    Ok(workspaces)
}

/// `listItems(db, workspaceId)`: the live items on a workspace (or on none) whose type exists,
/// as their ids and type ids. Each is hydrated, so a `spec` or an extension that is not JSON
/// throws.
fn live_items(c: &Connection, workspace_id: Option<&str>) -> Out<Vec<(Sql, Sql)>> {
    let owner = match workspace_id {
        Some(_) => "items.workspace_id = ?1",
        None => "items.workspace_id IS NULL",
    };
    let from = format!(
        "FROM items INNER JOIN item_types ON items.type_id = item_types.id \
         WHERE items.archived_at IS NULL AND {owner}"
    );
    let parameters: Vec<Sql> = workspace_id
        .map(|id| vec![Sql::Text(id.to_owned())])
        .unwrap_or_default();
    let mut statement = c.prepare(&format!(
        "SELECT items.id, items.type_id, items.spec {from}"
    ))?;
    let rows: Vec<(Sql, Sql, Sql)> = statement
        .query_map(rusqlite::params_from_iter(&parameters), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut items = Vec::new();
    for (id, type_id, spec) in rows {
        json_column(&spec, "items.spec")?;
        items.push((id, type_id));
    }
    if !items.is_empty() {
        let mut statement = c.prepare(&format!(
            "SELECT data FROM item_extensions WHERE item_id IN (SELECT items.id {from})"
        ))?;
        let data: Vec<Sql> = statement
            .query_map(rusqlite::params_from_iter(&parameters), |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for data in data {
            json_column(&data, "item_extensions.data")?;
        }
    }
    Ok(items)
}

/// One `projects` row, as `listProjects` reads it.
struct Project {
    id: String,
    name: Sql,
    key_prefix: Sql,
    managed_at: Sql,
    adopting_at: Sql,
    archived_at: Sql,
}

const PROJECT_COLUMNS: &str = "id, name, key_prefix, managed_at, adopting_at, archived_at";

fn project_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<[Sql; 6]> {
    Ok([
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ])
}

fn project_of(
    [id, name, key_prefix, managed_at, adopting_at, archived_at]: [Sql; 6],
) -> Out<Project> {
    Ok(Project {
        id: text(&id, "projects.id")?,
        name,
        key_prefix,
        managed_at,
        adopting_at,
        archived_at,
    })
}

/// `listProjects`: oldest first.
fn projects(c: &Connection) -> Out<Vec<Project>> {
    let mut statement = c.prepare_cached(&format!(
        "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY created_at ASC"
    ))?;
    let rows: Vec<[Sql; 6]> = statement
        .query_map([], project_from)?
        .collect::<rusqlite::Result<_>>()?;
    rows.into_iter().map(project_of).collect()
}

/// `getProject`.
fn project(c: &Connection, id: &str) -> Out<Option<Project>> {
    let row = c
        .query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
            [id],
            project_from,
        )
        .optional()?;
    row.map(project_of).transpose()
}

/// `activeProjectId`: the stored project when it is live, else the oldest live one.
fn active_project_id(c: &Connection) -> Out<Option<String>> {
    let live: Vec<Project> = projects(c)?
        .into_iter()
        .filter(|project| matches!(project.archived_at, Sql::Null))
        .collect();
    let stored = setting(c, ACTIVE_PROJECT_KEY)?;
    let chosen = live
        .iter()
        .find(|project| matches!(&stored, Some(Value::String(id)) if *id == project.id))
        .or_else(|| live.first());
    Ok(chosen.map(|project| project.id.clone()))
}

/// `previewProjectId`: the remembered project, while it exists. The remembered value is bound as
/// better-sqlite3 binds it: a number as a double; one it cannot bind throws there.
fn preview_project_id(c: &Connection) -> Out<Option<String>> {
    let bound = match setting(c, PREVIEW_PROJECT_KEY)? {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(id)) => Sql::Text(id),
        Some(Value::Number(number)) => Sql::Real(number.as_f64().unwrap_or(f64::NAN)),
        Some(other) => {
            return internal(format!(
                "gallery.previewProjectId: SQLite3 cannot bind {}",
                received(Some(&other))
            ));
        }
    };
    let id: Option<Sql> = c
        .query_row("SELECT id FROM projects WHERE id = ?1", [bound], |row| {
            row.get(0)
        })
        .optional()?;
    id.map(|id| text(&id, "projects.id")).transpose()
}

/// `getSetting` before its fallback.
fn setting(c: &Connection, key: &str) -> Out<Option<Value>> {
    let value: Option<Sql> = c
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?;
    value.map(|value| json_column(&value, key)).transpose()
}

/// `setSetting`.
fn set_setting(c: &Connection, now: i64, key: &str, value: &Value) -> Out<()> {
    c.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        (key, json_text(value), now),
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Views.

/// `listWorkspacesCommand`.
fn list_workspaces(c: &Connection, project_id: Option<&str>) -> Out<Value> {
    let rows = match project_id {
        None => list_workspace_rows(c)?,
        Some(project_id) => project_workspace_list(c, project_id)?,
    };
    let views = rows
        .iter()
        .map(|workspace| workspace_view(c, workspace))
        .collect::<Out<Vec<_>>>()?;
    Ok(json!({ "workspaces": views }))
}

/// `workspaceView`, held to `WorkspaceViewSchema`.
pub(crate) fn workspace_view(c: &Connection, workspace: &Workspace) -> Out<Value> {
    let id = text(&workspace.id, "workspaces.id")?;
    let project_id = match &workspace.project_id {
        Sql::Null => Value::Null,
        Sql::Text(id) => Value::String(id.clone()),
        _ => return internal("workspaces.project_id: not text"),
    };
    let kind = text(&workspace.kind, "workspaces.kind")?;
    let (label, summary) = if workspace.is(GIT_WORKTREE_KIND) {
        (
            workspace.text("name").to_owned(),
            format!(
                "{} · {}",
                workspace.text("repoPath"),
                workspace.text("baseBranch")
            ),
        )
    } else if workspace.is(FOLDER_KIND) {
        let path = workspace.text("path").to_owned();
        let summary = if workspace.config.get("perItemSubfolder") == Some(&Value::Bool(true)) {
            format!("{path} · a subfolder per ticket")
        } else {
            path.clone()
        };
        (path, summary)
    } else {
        let summary = match kind.as_str() {
            SCRATCH_KIND => {
                "scratch — a fresh directory per run, kept only until its output is posted".into()
            }
            NONE_KIND => {
                "none — no disk. The agent works through MCP servers and connectors.".into()
            }
            other => other.to_owned(),
        };
        (kind.clone(), summary)
    };
    let position = match &workspace.position {
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(position) => js::number(*position as f64),
        Sql::Real(position) if position.is_finite() => js::number(*position),
        _ => return internal("workspaces.position: not a number"),
    };
    let item_count = live_items(c, Some(&id))?.len();
    Ok(json!({
        "id": id,
        "projectId": project_id,
        "kind": kind,
        "label": label,
        "summary": summary,
        "problem": workspace_problem(workspace),
        "position": position,
        "itemCount": item_count,
        "config": Value::Object(workspace.config.clone()),
    }))
}

/// `listRepositoriesCommand`.
fn list_repositories(c: &Connection, jira: &Jira) -> Out<Value> {
    let views = git_workspaces(c)?
        .iter()
        .map(|workspace| repository_view(c, jira, workspace))
        .collect::<Out<Vec<_>>>()?;
    Ok(json!({ "repositories": views }))
}

/// `toView`, held to `RepositoryViewSchema`.
fn repository_view(c: &Connection, jira: &Jira, workspace: &Workspace) -> Out<Value> {
    let id = text(&workspace.id, "workspaces.id")?;
    let binding = match &workspace.project_id {
        Sql::Text(project_id) if !project_id.is_empty() => jira_binding(c, project_id)?,
        _ => None,
    };
    let field = |key: &str| workspace.config.get(key).cloned().unwrap_or(Value::Null);
    Ok(json!({
        "id": id,
        "name": field("name"),
        "description": field("description"),
        "repoPath": field("repoPath"),
        "baseBranch": field("baseBranch"),
        "testCommand": field("testCommand"),
        "lintCommand": field("lintCommand"),
        "buildCommand": field("buildCommand"),
        "checkTimeoutMinutes": field("checkTimeoutMinutes"),
        "extraWritablePaths": field("extraWritablePaths"),
        "itemCount": live_items(c, Some(&id))?.len(),
        "jira": jira_config_view(c, jira, binding.as_ref())?,
        "forge": {
            "openPr": field("forgeOpenPr"),
            "kind": field("forgeKind"),
            "remote": field("forgeRemote"),
            "draft": field("forgeDraft"),
            "templatePath": field("forgeTemplatePath"),
            "reviewers": field("forgeReviewers"),
        },
    }))
}

/// `getJiraBinding(db, projectId)?.config`, parsed by `JiraBindingConfigSchema`, which throws on
/// a binding it refuses.
fn jira_binding(c: &Connection, project_id: &str) -> Out<Option<Map<String, Value>>> {
    let config: Option<Sql> = c
        .query_row(
            "SELECT config FROM connector_bindings WHERE (project_id = ?1 AND connector = 'jira')",
            [project_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(config) = config else {
        return Ok(None);
    };
    let raw = json_column(&config, "connector_bindings.config")?;
    match parse_jira_binding(&raw) {
        Some(parsed) => Ok(Some(parsed)),
        None => internal("connector_bindings.config: refused by JiraBindingConfigSchema"),
    }
}

/// `JiraBindingConfigSchema.safeParse`: the parsed binding, or `None` where it fails.
pub fn parse_jira_binding(raw: &Value) -> Option<Map<String, Value>> {
    let fields = raw.as_object()?;
    let mut out = Map::new();
    for key in [
        "connectionId",
        "projectKey",
        "featureIssueType",
        "storyIssueType",
    ] {
        let value = match fields.get(key) {
            None | Some(Value::Null) => Value::Null,
            Some(Value::String(text)) => Value::String(text.clone()),
            Some(_) => return None,
        };
        out.insert(key.into(), value);
    }
    let fields_value = match fields.get("fields") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Object(record)) => Value::Object(record.clone()),
        Some(_) => return None,
    };
    out.insert("fields".into(), fields_value);
    let status_map = match fields.get("statusMap") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Object(record)) if record.values().all(Value::is_string) => {
            Value::Object(record.clone())
        }
        Some(_) => return None,
    };
    out.insert("statusMap".into(), status_map);
    let transition_fields = match fields.get("transitionFields") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Object(record)) => {
            let mut parsed = Map::new();
            for (status, config) in record {
                parsed.insert(status.clone(), transition_field(config)?);
            }
            Value::Object(parsed)
        }
        Some(_) => return None,
    };
    out.insert("transitionFields".into(), transition_fields);
    let create = match fields.get("createByDefault") {
        None => Value::Bool(true),
        Some(Value::Bool(flag)) => Value::Bool(*flag),
        Some(_) => return None,
    };
    out.insert("createByDefault".into(), create);
    Some(out)
}

/// `JiraTransitionFieldConfigSchema`.
fn transition_field(raw: &Value) -> Option<Value> {
    let fields = raw.as_object()?;
    let strings = |object: &Map<String, Value>, keys: &[&str]| -> Option<Map<String, Value>> {
        let mut out = Map::new();
        for key in keys {
            let value = object.get(*key).filter(|value| value.is_string())?;
            out.insert((*key).to_owned(), value.clone());
        }
        Some(out)
    };
    let mut requires = Vec::new();
    for field in fields.get("requires")?.as_array()? {
        let field = field.as_object()?;
        let mut parsed = strings(field, &["id", "name", "schemaType"])?;
        let mut allowed = Vec::new();
        for value in field.get("allowedValues")?.as_array()? {
            allowed.push(Value::Object(strings(
                value.as_object()?,
                &["id", "value"],
            )?));
        }
        parsed.insert("allowedValues".into(), Value::Array(allowed));
        requires.push(Value::Object(parsed));
    }
    let values = fields.get("values")?.as_object()?.clone();
    Some(json!({ "requires": requires, "values": values }))
}

/// `jiraConfigView`, held to `JiraConfigSchema`.
fn jira_config_view(
    c: &Connection,
    jira: &Jira,
    binding: Option<&Map<String, Value>>,
) -> Out<Value> {
    let field = |key: &str| {
        binding
            .and_then(|config| config.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let site = match binding.and_then(|config| config.get("connectionId")) {
        Some(Value::String(id)) if !id.is_empty() => c
            .query_row(
                "SELECT id, base_url, flavour, email FROM jira_connections WHERE id = ?1",
                [id],
                |row| Ok([row.get::<_, Sql>(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
            )
            .optional()?,
        _ => None,
    };
    let (base_url, flavour, email, configured) = match &site {
        None => (Value::Null, Value::Null, Value::Null, false),
        Some([id, base_url, flavour, email]) => {
            let nullable = |value: &Sql, what: &str| match value {
                Sql::Null => Ok(Value::Null),
                Sql::Text(text) => Ok(Value::String(text.clone())),
                _ => internal(format!("jira_connections.{what}: not text")),
            };
            let flavour = match flavour {
                Sql::Null => Value::Null,
                Sql::Text(text) if text == "cloud" || text == "datacenter" => {
                    Value::String(text.clone())
                }
                _ => return internal("jira_connections.flavour: not cloud or datacenter"),
            };
            (
                nullable(base_url, "base_url")?,
                flavour,
                nullable(email, "email")?,
                jira.has_token(id)?,
            )
        }
    };
    let create = binding
        .and_then(|config| config.get("createByDefault"))
        .cloned()
        .unwrap_or(Value::Bool(true));
    Ok(json!({
        "connectionId": field("connectionId"),
        "baseUrl": base_url,
        "flavour": flavour,
        "projectKey": field("projectKey"),
        "email": email,
        "featureIssueType": field("featureIssueType"),
        "storyIssueType": field("storyIssueType"),
        "fields": field("fields"),
        "createByDefault": create,
        "statusMap": field("statusMap"),
        "transitionFields": field("transitionFields"),
        "credentialsConfigured": configured,
    }))
}

// ---------------------------------------------------------------------------------------------
// Writes.

/// What `createRepositoryCommand` made, for the two channels that answer with it.
enum Made {
    Refused(String),
    Made(Attached),
}

struct Attached {
    workspace_id: String,
    adopted: usize,
    project: Value,
}

/// `createRepositoryCommand` after its path check: the project it joins, the refusals, the
/// workspace, its project, and the items it adopts.
fn create_repository_rows(
    c: &Connection,
    ids: &dyn Ids,
    now: i64,
    input: &NewRepository,
) -> Out<Made> {
    // `projectToJoin`.
    let asked = match &input.project_id {
        Some(id) => Some(id.clone()),
        None => active_project_id(c)?,
    };
    let joining = match asked {
        None => None,
        Some(id) => match project(c, &id)? {
            None => return Ok(Made::Refused(NO_PROJECT.into())),
            Some(found) if !matches!(found.adopting_at, Sql::Null) => {
                return Ok(Made::Refused(format!(
                    "\"{}\" is being moved to your organisation's record. Wait for the move to finish, then change its repositories.",
                    js_string(&found.name)
                )));
            }
            Some(found) => {
                if preview_project_id(c)?.as_deref() == Some(found.id.as_str()) {
                    None
                } else {
                    Some(found)
                }
            }
        },
    };

    let requested = input
        .key_prefix
        .as_deref()
        .map(|prefix| js_trim(prefix).to_uppercase())
        .filter(|prefix| !prefix.is_empty());
    if let (Some(_), Some(joining)) = (&requested, &joining) {
        return Ok(Made::Refused(format!(
            "{} joins {}, whose key prefix is {} — a prefix is a project's, and fixed when the project is made, so a repository joining one has none to choose. Omit it.",
            input.name,
            js_string(&joining.name),
            js_string(&joining.key_prefix)
        )));
    }
    if let Some(requested) = &requested
        && taken_key_prefixes(c)?.contains(requested)
    {
        return Ok(Made::Refused(format!(
            "The key prefix \"{requested}\" is already in use by another project, and a prefix is one project's — both would number their tickets from the same counter. Omit it and EO derives a free one from the name."
        )));
    }
    let existing = git_workspaces(c)?;
    if existing
        .iter()
        .any(|workspace| workspace.text("repoPath") == input.repo_path)
    {
        return Ok(Made::Refused(format!(
            "{} is already attached to EO as a repository.",
            input.repo_path
        )));
    }
    let was_first = git_workspaces(c)?.is_empty();

    // `createGitWorkspace`.
    let given = json!({
        "name": input.name,
        "description": input.description,
        "repoPath": input.repo_path,
        "baseBranch": input.base_branch,
        "testCommand": input.test_command,
        "lintCommand": input.lint_command,
        "buildCommand": input.build_command,
    });
    let Ok(config) = parse_git(&given) else {
        return internal("a repository's configuration its schema refuses");
    };
    let workspace_id = ids.new_id();
    c.execute(
        "INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) \
         VALUES (?1, NULL, ?2, ?3, 0, ?4, ?4)",
        (
            &workspace_id,
            GIT_WORKTREE_KIND,
            json_text(&Value::Object(config.clone())),
            now,
        ),
    )?;

    let (project_id, project_name) = match &joining {
        Some(joining) => {
            add_workspace_to_project(c, now, &joining.id, &workspace_id)?;
            (joining.id.clone(), text(&joining.name, "projects.name")?)
        }
        None => {
            let prefix = match requested {
                Some(prefix) => prefix,
                None => suggest_key_prefix(c, &input.name)?,
            };
            let name = config
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let project_id = create_project(c, ids, now, &name, &prefix, &workspace_id)?;
            set_setting(
                c,
                now,
                ACTIVE_PROJECT_KEY,
                &Value::String(project_id.clone()),
            )?;
            settle_seeded_pipelines(c, now, &project_id)?;
            (project_id, name)
        }
    };
    let adopted = if was_first {
        adopt_projectless_items(c, now, &workspace_id, &project_id)?
    } else {
        0
    };
    Ok(Made::Made(Attached {
        workspace_id,
        adopted,
        project: json!({ "id": project_id, "name": project_name, "created": joining.is_none() }),
    }))
}

/// `takenKeyPrefixes`.
pub(crate) fn taken_key_prefixes(c: &Connection) -> Out<HashSet<String>> {
    let mut statement = c.prepare_cached("SELECT key_prefix FROM projects")?;
    let prefixes: Vec<Sql> = statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(prefixes
        .into_iter()
        .filter_map(|prefix| match prefix {
            Sql::Text(prefix) => Some(prefix),
            _ => None,
        })
        .collect())
}

/// `suggestKeyPrefix`: up to four letters or digits of the name, no leading digits, `EO` for
/// none, and a number after it until it is free.
fn suggest_key_prefix(c: &Connection, name: &str) -> Out<String> {
    let letters: String = name
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        .collect();
    let first: String = letters.chars().take(4).collect();
    let first = if first.is_empty() {
        "EO".to_owned()
    } else {
        first
    };
    let base = first.trim_start_matches(|c: char| c.is_ascii_digit());
    let base = if base.is_empty() { "EO" } else { base };
    let taken = taken_key_prefixes(c)?;
    if !taken.contains(base) {
        return Ok(base.to_owned());
    }
    let mut suffix = 2u64;
    loop {
        let candidate = format!("{base}{suffix}");
        if !taken.contains(&candidate) {
            return Ok(candidate);
        }
        suffix += 1;
    }
}

/// `addWorkspaceToProject`: appended one past the highest position the project holds.
pub(crate) fn add_workspace_to_project(
    c: &Connection,
    now: i64,
    project_id: &str,
    workspace_id: &str,
) -> Out<()> {
    let Some(workspace) = read_workspace(c, workspace_id)? else {
        return Ok(());
    };
    if matches!(&workspace.project_id, Sql::Text(id) if id == project_id) {
        return Ok(());
    }
    let mut statement =
        c.prepare_cached("SELECT position FROM workspaces WHERE project_id = ?1")?;
    let positions: Vec<Sql> = statement
        .query_map([project_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut position = 0.0_f64;
    for held in positions {
        let held = match held {
            #[allow(clippy::cast_precision_loss)]
            Sql::Integer(held) => held as f64,
            Sql::Real(held) => held,
            _ => return internal("workspaces.position: not a number"),
        };
        position = position.max(held + 1.0);
    }
    update_workspace_project(c, now, workspace_id, project_id, position)
}

/// `updateWorkspaceProject`: the workspace, and its memories and skills with it.
fn update_workspace_project(
    c: &Connection,
    now: i64,
    workspace_id: &str,
    project_id: &str,
    position: f64,
) -> Out<()> {
    c.execute(
        "UPDATE workspaces SET project_id = ?1, position = ?2, updated_at = ?3 WHERE id = ?4",
        (project_id, js_number_sql(position), now, workspace_id),
    )?;
    c.execute(
        "UPDATE memories SET project_id = ?1 WHERE (scope_kind = 'workspace' AND scope_id = ?2)",
        (project_id, workspace_id),
    )?;
    c.execute(
        "UPDATE skills SET project_id = ?1 WHERE (scope = 'workspace' AND scope_id = ?2)",
        (project_id, workspace_id),
    )?;
    Ok(())
}

/// `createDefaultProject`: a project named after the workspace, holding it, with its own copy
/// of the installation's item types.
fn create_project(
    c: &Connection,
    ids: &dyn Ids,
    now: i64,
    name: &str,
    key_prefix: &str,
    workspace_id: &str,
) -> Out<String> {
    let id = ids.new_id();
    c.execute(
        "INSERT INTO projects (id, name, key_prefix, managed_at, created_at, updated_at) \
         VALUES (?1, ?2, ?3, NULL, ?4, ?4)",
        (&id, name, key_prefix, now),
    )?;
    update_workspace_project(c, now, workspace_id, &id, 0.0)?;
    copy_item_types_minting(c, now, &id, &|| ids.new_id())?;
    Ok(id)
}

/// `copyItemTypesToProject`: each installation type the project lacks, its spec shape and
/// action overrides as `toDomain` parsed them, each new row's id from `mint` (a writer's ids,
/// rust/W8.md LB-1, LE-1).
pub(crate) fn copy_item_types_minting(
    c: &Connection,
    now: i64,
    project_id: &str,
    mint: &dyn Fn() -> String,
) -> Out<()> {
    let mut statement = c.prepare_cached(
        "SELECT pack_slug, slug, label, plural, container, spec_shape, action_overrides \
         FROM item_types WHERE project_id IS NULL ORDER BY created_at ASC, slug ASC",
    )?;
    let rows: Vec<[Sql; 7]> = statement
        .query_map([], |row| {
            Ok([
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ])
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut parsed = Vec::new();
    for [pack, slug, label, plural, container, shape, overrides] in rows {
        let (shape, overrides) = item_type_json(&shape, &overrides)?;
        parsed.push((
            pack,
            slug,
            label,
            plural,
            drizzle_boolean(&container),
            shape,
            overrides,
        ));
    }
    for (pack, slug, label, plural, container, shape, overrides) in parsed {
        let held: Option<Sql> = c
            .query_row(
                "SELECT id FROM item_types WHERE (project_id = ?1 AND pack_slug = ?2 AND slug = ?3)",
                (project_id, &pack, &slug),
                |row| row.get(0),
            )
            .optional()?;
        if held.is_some() {
            continue;
        }
        c.execute(
            "INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                mint(),
                project_id,
                pack,
                slug,
                label,
                plural,
                i64::from(container),
                json_text(&shape),
                json_text(&overrides),
                now
            ],
        )?;
    }
    Ok(())
}

/// An item type's two JSON columns as `toDomain` reads them: `specShapeOf` and
/// `actionOverridesOf`, each its schema's output or the empty value.
fn item_type_json(shape: &Sql, overrides: &Sql) -> Out<(Value, Value)> {
    let shape = json_column(shape, "item_types.spec_shape")?;
    let overrides = json_column(overrides, "item_types.action_overrides")?;
    let shape = spec_shape(&shape)
        .map(Value::Object)
        .unwrap_or_else(|| json!({ "type": "object", "properties": {}, "required": [] }));
    let overrides = if overrides.is_null() {
        json!({})
    } else {
        overrides
    };
    let overrides = action_overrides(&overrides)
        .map(Value::Object)
        .unwrap_or_else(|| json!({}));
    Ok((shape, overrides))
}

/// `SpecShapeSchema.safeParse` (loose): the schema's keys first, in its order, then the rest as
/// they were.
fn spec_shape(raw: &Value) -> Option<Map<String, Value>> {
    let fields = raw.as_object()?;
    let mut out = Map::new();
    match fields.get("type") {
        None => {}
        Some(Value::String(kind)) if kind == "object" => {}
        Some(_) => return None,
    }
    out.insert("type".into(), json!("object"));
    let properties = match fields.get("properties") {
        None => Map::new(),
        Some(Value::Object(properties)) => {
            let mut parsed = Map::new();
            for (name, property) in properties {
                if name.is_empty() {
                    return None;
                }
                parsed.insert(name.clone(), Value::Object(spec_property(property)?));
            }
            parsed
        }
        Some(_) => return None,
    };
    out.insert("properties".into(), Value::Object(properties));
    let required = match fields.get("required") {
        None => Vec::new(),
        Some(Value::Array(names))
            if names
                .iter()
                .all(|name| name.as_str().is_some_and(|name| !name.is_empty())) =>
        {
            names.clone()
        }
        Some(_) => return None,
    };
    out.insert("required".into(), Value::Array(required));
    extras(fields, &["type", "properties", "required"], &mut out);
    Some(out)
}

/// `SpecPropertySchema` (loose).
fn spec_property(raw: &Value) -> Option<Map<String, Value>> {
    let fields = raw.as_object()?;
    let mut out = Map::new();
    match fields.get("type") {
        Some(Value::String(kind))
            if ["string", "number", "boolean", "array"].contains(&kind.as_str()) =>
        {
            out.insert("type".into(), Value::String(kind.clone()));
        }
        _ => return None,
    }
    if let Some(items) = fields.get("items") {
        let items = items.as_object()?;
        let kind = items.get("type").filter(|kind| kind.is_string())?;
        let mut parsed = Map::new();
        parsed.insert("type".into(), kind.clone());
        extras(items, &["type"], &mut parsed);
        out.insert("items".into(), Value::Object(parsed));
    }
    if let Some(values) = fields.get("enum") {
        let values = values.as_array()?;
        if values.is_empty() || !values.iter().all(Value::is_string) {
            return None;
        }
        out.insert("enum".into(), Value::Array(values.clone()));
    }
    for key in ["title", "description"] {
        if let Some(value) = fields.get(key) {
            if !value.as_str().is_some_and(|text| !text.is_empty()) {
                return None;
            }
            out.insert(key.into(), value.clone());
        }
    }
    for key in ["x-eo-criteria", "x-eo-criteria-offer", "x-eo-added"] {
        if let Some(value) = fields.get(key) {
            if !value.is_boolean() {
                return None;
            }
            out.insert(key.into(), value.clone());
        }
    }
    extras(
        fields,
        &[
            "type",
            "items",
            "enum",
            "title",
            "description",
            "x-eo-criteria",
            "x-eo-criteria-offer",
            "x-eo-added",
        ],
        &mut out,
    );
    Some(out)
}

/// A loose object's keys its schema does not name, after the ones it does.
fn extras(fields: &Map<String, Value>, known: &[&str], out: &mut Map<String, Value>) {
    for (key, value) in fields {
        if !known.contains(&key.as_str()) {
            out.insert(key.clone(), value.clone());
        }
    }
}

/// `ActionOverridesSchema.safeParse`.
fn action_overrides(raw: &Value) -> Option<Map<String, Value>> {
    let record = raw.as_object()?;
    let mut out = Map::new();
    for (action, value) in record {
        if action.is_empty() {
            return None;
        }
        let value = value.as_object()?;
        let mut parsed = Map::new();
        for key in ["schema", "resultKey", "poster"] {
            let text = value
                .get(key)
                .filter(|text| text.as_str().is_some_and(|text| !text.is_empty()))?;
            parsed.insert(key.into(), text.clone());
        }
        out.insert(action.clone(), Value::Object(parsed));
    }
    Some(out)
}

/// `settleSeededPipelines`: with this the one project of this machine's own, each shared
/// pipeline (but those that stay shared) is archived when it holds nothing and adopted by it
/// otherwise.
pub(crate) fn settle_seeded_pipelines(c: &Connection, now: i64, project_id: &str) -> Out<()> {
    let preview = preview_project_id(c)?;
    let owners: Vec<Project> = projects(c)?
        .into_iter()
        .filter(|project| {
            Some(project.id.as_str()) != preview.as_deref()
                && matches!(project.managed_at, Sql::Null)
        })
        .collect();
    if owners.len() != 1 || owners[0].id != project_id {
        return Ok(());
    }
    // `listPipelines(db)`: live, never a trial, each read whole.
    let mut statement = c.prepare(&format!(
        "SELECT id, project_id, name, archived_at, {} FROM pipelines WHERE trial_at IS NULL \
         ORDER BY position ASC, id ASC",
        PIPELINE_JSON.join(", ")
    ))?;
    let width = 4 + PIPELINE_JSON.len();
    let rows: Vec<Vec<Sql>> = statement
        .query_map([], |row| (0..width).map(|index| row.get(index)).collect())?
        .collect::<rusqlite::Result<_>>()?;
    let mut live = Vec::new();
    for row in rows {
        for (column, value) in PIPELINE_JSON.iter().zip(&row[4..]) {
            json_column(value, column)?;
        }
        if matches!(row[3], Sql::Null) {
            live.push((row[0].clone(), row[1].clone(), row[2].clone()));
        }
    }
    for (id, owner, name) in live {
        if !matches!(owner, Sql::Null) || stays_shared(c, &id, &name)? {
            continue;
        }
        let holding: Option<Sql> = c
            .query_row(
                "SELECT id FROM items WHERE pipeline_id = ?1 LIMIT 1",
                [&id],
                |row| row.get(0),
            )
            .optional()?;
        if holding.is_none() {
            c.execute(
                "UPDATE pipelines SET archived_at = ?1, updated_at = ?1 WHERE id = ?2",
                (now, &id),
            )?;
        } else {
            c.execute(
                "UPDATE pipelines SET project_id = ?1, updated_at = ?2 WHERE id = ?3",
                (project_id, now, &id),
            )?;
        }
    }
    Ok(())
}

/// `staysShared`: the Suggestions queue, or a pipeline whose every step is off the board.
fn stays_shared(c: &Connection, id: &Sql, name: &Sql) -> Out<bool> {
    if matches!(name, Sql::Text(name) if name == SUGGESTIONS_PIPELINE_NAME) {
        return Ok(true);
    }
    let mut statement =
        c.prepare_cached("SELECT off_board FROM pipeline_steps WHERE pipeline_id = ?1")?;
    let off_board: Vec<Sql> = statement
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(!off_board.is_empty() && off_board.iter().all(drizzle_boolean))
}

/// `adoptProjectlessItems`: every live item on no workspace moves to this one and its project,
/// and to the project's own row of its type where there is exactly one.
fn adopt_projectless_items(
    c: &Connection,
    now: i64,
    workspace_id: &str,
    project_id: &str,
) -> Out<usize> {
    let orphans = live_items(c, None)?;
    for (item_id, type_id) in &orphans {
        let held = c
            .query_row(
                "SELECT pack_slug, slug, spec_shape, action_overrides FROM item_types WHERE id = ?1",
                [type_id],
                |row| Ok([row.get::<_, Sql>(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
            )
            .optional()?;
        let adopted = match held {
            None => None,
            Some([pack, slug, shape, overrides]) => {
                item_type_json(&shape, &overrides)?;
                resolve_item_type(c, project_id, &pack, &slug)?
            }
        };
        match adopted {
            Some(type_id) => c.execute(
                "UPDATE items SET workspace_id = ?1, project_id = ?2, updated_at = ?3, type_id = ?4 WHERE id = ?5",
                (workspace_id, project_id, now, &type_id, item_id),
            )?,
            None => c.execute(
                "UPDATE items SET workspace_id = ?1, project_id = ?2, updated_at = ?3 WHERE id = ?4",
                (workspace_id, project_id, now, item_id),
            )?,
        };
    }
    Ok(orphans.len())
}

/// `resolveItemType(db, projectId, { packSlug, slug })`: the one row in the project's scope, or
/// `None` where there is none or more than one (whose refusal reads every type in the scope).
fn resolve_item_type(c: &Connection, project_id: &str, pack: &Sql, slug: &Sql) -> Out<Option<Sql>> {
    let mut statement = c.prepare_cached(
        "SELECT id, spec_shape, action_overrides FROM item_types \
         WHERE (project_id = ?1 AND pack_slug = ?2 AND slug = ?3) ORDER BY pack_slug ASC",
    )?;
    let matches: Vec<[Sql; 3]> = statement
        .query_map((project_id, pack, slug), |row| {
            Ok([row.get(0)?, row.get(1)?, row.get(2)?])
        })?
        .collect::<rusqlite::Result<_>>()?;
    for [_, shape, overrides] in &matches {
        item_type_json(shape, overrides)?;
    }
    if let [[id, _, _]] = matches.as_slice() {
        return Ok(Some(id.clone()));
    }
    if matches.len() < 2 {
        // `listItemTypes(db, projectId)`, read for the refusal's words.
        let mut statement = c.prepare_cached(
            "SELECT spec_shape, action_overrides FROM item_types WHERE project_id = ?1 \
             ORDER BY created_at ASC, slug ASC",
        )?;
        let rows: Vec<[Sql; 2]> = statement
            .query_map([project_id], |row| Ok([row.get(0)?, row.get(1)?]))?
            .collect::<rusqlite::Result<_>>()?;
        for [shape, overrides] in &rows {
            item_type_json(shape, overrides)?;
        }
    }
    Ok(None)
}

/// `createWorkspaceCommand` for every kind but git.
fn create_other_workspace(
    c: &Connection,
    ids: &dyn Ids,
    now: i64,
    input: &NewWorkspace,
) -> Out<Done> {
    let project_id = match &input.project_id {
        Some(id) => Some(id.clone()),
        None => active_project_id(c)?,
    };
    let Some(project_id) = project_id else {
        let kind = &input.kind;
        return Ok(refusal(format!(
            "A {kind} workspace attaches to a project, and this installation has none yet. A project is named after the first workspace on it, and a {kind} workspace has no name to give one — attach a repository or a folder first."
        )));
    };
    if !projects(c)?.iter().any(|project| project.id == project_id) {
        return Ok(refusal(NO_PROJECT));
    }
    if let Some(problem) = config_problem(&input.kind, &input.config) {
        return Ok(refusal(problem));
    }
    // Inside the command's `try`: a workspace its kind's schema refuses is thrown here and
    // answered in zod's words, which the backend has.
    let Ok(members) = project_workspace_list(c, &project_id) else {
        return Ok(Done::HandBack);
    };
    let kind = Sql::Text(input.kind.clone());
    let given = if input.config.is_null() {
        json!({})
    } else {
        input.config.clone()
    };
    let Some(config) = parse_config(&kind, &given) else {
        return internal("a configuration its kind refuses");
    };
    if input.kind == FOLDER_KIND
        && let Some(problem) =
            folder_path_problem(config.get("path").and_then(Value::as_str).unwrap_or(""))
    {
        return Ok(refusal(problem));
    }
    let id = ids.new_id();
    #[allow(clippy::cast_possible_wrap)]
    let position = members.len() as i64;
    c.execute(
        "INSERT INTO workspaces (id, project_id, kind, config, position, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        (
            &id,
            &project_id,
            &input.kind,
            json_text(&Value::Object(config.clone())),
            position,
            now,
        ),
    )?;
    let workspace = Workspace {
        id: Sql::Text(id),
        project_id: Sql::Text(project_id),
        kind,
        config,
        position: Sql::Integer(position),
    };
    Ok(Done::Answer(
        json!({ "ok": true, "workspace": workspace_view(c, &workspace)?, "problem": null }),
        true,
    ))
}

/// How `updateWorkspaceCommand` goes on after its first reads.
enum Started {
    Done(Done),
    /// The git kind: `updateRepositoryCommand` with these keys of the patch.
    Git(Map<String, Value>),
}

/// The keys `gitRepositoryPatch` forwards.
const GIT_PATCH_KEYS: [&str; 15] = [
    "name",
    "description",
    "repoPath",
    "baseBranch",
    "testCommand",
    "lintCommand",
    "buildCommand",
    "checkTimeoutMinutes",
    "forgeOpenPr",
    "forgeKind",
    "forgeRemote",
    "forgeDraft",
    "forgeTemplatePath",
    "forgeReviewers",
    "extraWritablePaths",
];

/// `updateWorkspaceCommand` up to the git kind's delegation, and the whole of it for any other.
fn update_workspace_start(c: &Connection, now: i64, id: &str, patch: &Value) -> Out<Started> {
    let Some(workspace) = read_workspace(c, id)? else {
        return Ok(Started::Done(refusal(NO_WORKSPACE)));
    };
    // `(input.config ?? {})`.
    let patch = if patch.is_null() {
        json!({})
    } else {
        patch.clone()
    };
    let Some(merged) = spread(&workspace.config, &patch, keeps_unknown(&workspace.kind)) else {
        return Ok(Started::Done(Done::HandBack));
    };
    let kind = text(&workspace.kind, "workspaces.kind")?;
    if let Some(problem) = config_problem(&kind, &Value::Object(merged)) {
        return Ok(Started::Done(refusal(problem)));
    }
    if kind == GIT_WORKTREE_KIND {
        // `gitRepositoryPatch`: `key in patch`, which throws on anything but an object.
        let forwarded = match &patch {
            Value::Object(fields) => GIT_PATCH_KEYS
                .iter()
                .filter_map(|key| {
                    fields
                        .get(*key)
                        .map(|value| ((*key).to_owned(), value.clone()))
                })
                .collect(),
            Value::Array(_) => Map::new(),
            _ => {
                return internal(
                    "TypeError: Cannot use 'in' operator on a patch that is not an object",
                );
            }
        };
        return Ok(Started::Git(forwarded));
    }
    // Inside the command's `try`, the view's items too: one whose JSON does not parse is thrown
    // there and answered in V8's words, which the backend has. Asked before anything is written,
    // since the update changes no item.
    if live_items(c, Some(id)).is_err() {
        return Ok(Started::Done(Done::HandBack));
    }
    let updated = update_workspace_row(c, now, id, &patch)?;
    Ok(Started::Done(Done::Answer(
        json!({ "ok": true, "workspace": workspace_view(c, &updated)?, "problem": null }),
        true,
    )))
}

/// `updateWorkspace(db, id, { config: patch })`: the patch spread over what is stored, parsed
/// by the row's kind, and written with `updated_at`.
fn update_workspace_row(c: &Connection, now: i64, id: &str, patch: &Value) -> Out<Workspace> {
    let Some(current) = read_workspace(c, id)? else {
        return internal(format!("no workspace with id {id}"));
    };
    let Some(merged) = spread(&current.config, patch, keeps_unknown(&current.kind)) else {
        return internal("a patch spread into lone surrogates");
    };
    let Some(config) = parse_config(&current.kind, &Value::Object(merged)) else {
        return internal("workspaces.config: refused by its kind's schema");
    };
    c.execute(
        "UPDATE workspaces SET config = ?1, updated_at = ?2 WHERE id = ?3",
        (json_text(&Value::Object(config.clone())), now, id),
    )?;
    Ok(Workspace { config, ..current })
}

/// `updateRepositoryCommand` after its path check: the duplicate refusal, the reviewers, the
/// patch, and the answer.
fn update_repository_rows(
    c: &Connection,
    now: i64,
    jira: &Jira,
    workspace: &Workspace,
    patch: &Map<String, Value>,
    shown: As,
) -> Out<Done> {
    if let Some(Value::String(path)) = patch.get("repoPath") {
        let holder = git_workspaces(c)?
            .into_iter()
            .find(|other| other.text("repoPath") == path && other.id != workspace.id);
        if let Some(holder) = holder {
            let theirs = holder.text("name");
            let ours = workspace.text("name");
            return Ok(refusal(format!(
                "{path} is already attached to EO as {theirs}, and one checkout is one repository — two records for it would mint keys and cut worktrees over the same branches. Point {ours} at a different checkout, or remove {theirs} first. Nothing changed."
            )));
        }
    }
    let mut patch = patch.clone();
    if let Some(entries) = patch.get("forgeReviewers") {
        match normalise_reviewers(Some(entries)) {
            Ok(reviewers) => {
                patch.insert(
                    "forgeReviewers".into(),
                    Value::Array(reviewers.into_iter().map(Value::String).collect()),
                );
            }
            Err(problem) => return Ok(refusal(format!("{problem} Nothing changed."))),
        }
    }
    let id = text(&workspace.id, "workspaces.id")?;
    let updated = update_workspace_row(c, now, &id, &Value::Object(patch))?;
    let answer = match shown {
        As::Repository => json!({
            "ok": true,
            "repository": repository_view(c, jira, &updated)?,
            "problem": null,
        }),
        As::Workspace => match read_workspace(c, &id)? {
            Some(after) => {
                json!({ "ok": true, "workspace": workspace_view(c, &after)?, "problem": null })
            }
            None => return Ok(refusal(NO_WORKSPACE)),
        },
    };
    Ok(Done::Answer(answer, true))
}

// ---------------------------------------------------------------------------------------------
// Columns and JSON, as drizzle and JavaScript read and write them.

/// A `{ mode: "json" }` column: `JSON.parse` of what is stored, SQL `NULL` as `null`, and the
/// value's numbers and keys as JavaScript holds them.
fn json_column(value: &Sql, what: &str) -> Out<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(number) => Ok(js::number(*number as f64)),
        Sql::Real(number) => Ok(js::number(*number)),
        Sql::Text(text) => serde_json::from_str::<Value>(text)
            .map(|value| js_value(&value))
            .map_err(|error| Fault(format!("{what}: {error}"))),
        Sql::Blob(_) => internal(format!("{what}: a blob is not JSON")),
    }
}

/// A parsed value as JavaScript holds it: every number a double, and every object's keys in
/// JavaScript's order (array indices first, ascending, then the rest as written).
fn js_value(value: &Value) -> Value {
    match value {
        Value::Number(number) => js::number(number.as_f64().unwrap_or(f64::NAN)),
        Value::Array(items) => Value::Array(items.iter().map(js_value).collect()),
        Value::Object(fields) => {
            let mut indices: Vec<(u32, &String, &Value)> = fields
                .iter()
                .filter_map(|(key, value)| array_index(key).map(|index| (index, key, value)))
                .collect();
            indices.sort_by_key(|(index, _, _)| *index);
            let mut out: Map<String, Value> = indices
                .into_iter()
                .map(|(_, key, value)| (key.clone(), js_value(value)))
                .collect();
            for (key, value) in fields {
                if array_index(key).is_none() {
                    out.insert(key.clone(), js_value(value));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// A key JavaScript treats as an array index: `0`, or digits without a leading zero, below 2³²−1.
fn array_index(key: &str) -> Option<u32> {
    if key.is_empty()
        || !key.bytes().all(|byte| byte.is_ascii_digit())
        || (key.len() > 1 && key.starts_with('0'))
    {
        return None;
    }
    key.parse::<u32>().ok().filter(|index| *index != u32::MAX)
}

/// `JSON.stringify`, as drizzle writes a JSON column.
fn json_text(value: &Value) -> String {
    js_value(value).to_string()
}

/// A JavaScript number bound as better-sqlite3 binds it into an integer column.
fn js_number_sql(number: f64) -> Sql {
    if number.fract() == 0.0 && number.abs() < MAX_SAFE {
        #[allow(clippy::cast_possible_truncation)]
        return Sql::Integer(number as i64);
    }
    Sql::Real(number)
}

/// A text column.
fn text(value: &Sql, what: &str) -> Out<String> {
    match value {
        Sql::Text(text) => Ok(text.clone()),
        _ => internal(format!("{what}: not text")),
    }
}

/// `String(value)` of a column, as a template literal writes it.
fn js_string(value: &Sql) -> String {
    match value {
        Sql::Null => "null".into(),
        #[allow(clippy::cast_precision_loss)]
        Sql::Integer(number) => js::number(*number as f64).to_string(),
        Sql::Real(number) => match js::number(*number) {
            Value::Null => "NaN".into(),
            number => number.to_string(),
        },
        Sql::Text(text) => text.clone(),
        Sql::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `{ mode: "boolean" }`: `Number(value) === 1`.
fn drizzle_boolean(value: &Sql) -> bool {
    let value = match value {
        Sql::Null => rusqlite::types::ValueRef::Null,
        Sql::Integer(number) => rusqlite::types::ValueRef::Integer(*number),
        Sql::Real(number) => rusqlite::types::ValueRef::Real(*number),
        Sql::Text(text) => rusqlite::types::ValueRef::Text(text.as_bytes()),
        Sql::Blob(bytes) => rusqlite::types::ValueRef::Blob(bytes),
    };
    js::drizzle_bool(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn joins_a_path_as_node_does() {
        assert_eq!(path_join("/a/b", ".git"), "/a/b/.git");
        assert_eq!(path_join("/a/b/", ".git"), "/a/b/.git");
        assert_eq!(path_join("/a/b/..", ".git"), "/a/.git");
        assert_eq!(path_join("/../..", ".git"), "/.git");
        assert_eq!(path_join("a/../../b", ".git"), "../b/.git");
        assert_eq!(path_join("./a//./b", ".git"), "a/b/.git");
        assert_eq!(path_join("", ".git"), ".git");
    }

    #[test]
    fn parses_a_git_configuration_in_the_schema_order() {
        let parsed = parse_git(
            &json!({ "zzz": 1, "repoPath": "/a", "forgeDraft": true, "name": "n", "extraWritablePaths": [" /x "] }),
        );
        let Ok(parsed) = parsed else {
            panic!("refused");
        };
        assert_eq!(
            Value::Object(parsed).to_string(),
            r#"{"name":"n","description":null,"repoPath":"/a","baseBranch":"main","testCommand":null,"lintCommand":null,"buildCommand":null,"checkTimeoutMinutes":10,"forgeOpenPr":false,"forgeKind":null,"forgeRemote":"origin","forgeDraft":true,"forgeTemplatePath":null,"forgeReviewers":[],"extraWritablePaths":["/x"]}"#
        );
    }

    #[test]
    fn orders_keys_as_javascript_does() {
        let value: Value =
            serde_json::from_str(r#"{"b":1,"10":2,"2":3,"02":4,"a":5.0}"#).unwrap_or_default();
        assert_eq!(json_text(&value), r#"{"2":3,"10":2,"b":1,"02":4,"a":5}"#);
    }

    #[test]
    fn refuses_reviewers_with_a_space_or_a_comma() {
        assert_eq!(
            normalise_reviewers(Some(&json!([" a ", "", "b", "a"]))),
            Ok(vec!["a".to_owned(), "b".to_owned()])
        );
        assert!(normalise_reviewers(Some(&json!(["a b"]))).is_err());
        assert!(normalise_reviewers(Some(&json!(["a,b"]))).is_err());
        assert!(normalise_reviewers(Some(&json!(["a\u{3000}b"]))).is_err());
    }
}
