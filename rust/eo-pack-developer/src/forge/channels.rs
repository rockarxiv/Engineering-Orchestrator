//! `forge:detect` (`ipc/forgeCommands.ts`, F-06) answered on the core's actor under
//! `pack-developer`, and the gallery's forge CLI lines that read it (`gallery/forgeNeeds.ts`'
//! `forgeLine`, EO-663), which the core's needs check asks through the `Pack` trait
//! (`forge.needs`, rust/W8.md P2b).

use std::rc::Rc;

use eo_core::core::store::Store;
use eo_core::ported::{expected, object, ok, refused};
use serde_json::{Value, json};

use super::cli::{self, cli_for};
use crate::workspace::state::{get_git_workspace, project_git_workspaces};

/// The channels.
pub const CHANNELS: [&str; 1] = ["forge:detect"];

/// `createCliRunner(20_000)`: how long `forge:detect` waits on `auth status`.
const DETECT_TIMEOUT_MS: u64 = 20_000;

/// `{ repositoryId: z.string() }`.
fn repository_id(payload: Option<&Value>) -> Result<String, Vec<String>> {
    let fields = object(payload)?;
    match fields.get("repositoryId") {
        Some(Value::String(id)) => Ok(id.clone()),
        other => Err(vec![expected("string", other)]),
    }
}

/// What `detectForge` found, in the contract's order.
fn found(
    remote_url: Option<&str>,
    host: Option<&str>,
    kind: Option<&str>,
    installed: bool,
    authenticated: bool,
    template_path: Option<&str>,
    problem: Option<String>,
) -> Value {
    json!({
        "remoteUrl": remote_url,
        "host": host,
        "kind": kind,
        "cliInstalled": installed,
        "authenticated": authenticated,
        "templatePath": template_path,
        "problem": problem,
    })
}

/// `detectForge(db, { repositoryId })`: every step separately, so a person checks the right thing.
pub async fn detect(store: &Store, repository_id: &str) -> Result<Value, String> {
    let blank = |problem: String| found(None, None, None, false, false, None, Some(problem));
    let Some(workspace) = get_git_workspace(store, repository_id).map_err(|thrown| thrown.0)?
    else {
        return Ok(blank("That repository no longer exists.".to_owned()));
    };
    let config = &workspace["config"];
    let field = |key: &str| config[key].as_str().unwrap_or_default().to_owned();
    let (repo_path, base_branch, remote) =
        (field("repoPath"), field("baseBranch"), field("forgeRemote"));
    let Ok(url) = crate::workspace::git::remote_url(&repo_path, &remote).await else {
        return Ok(blank(format!("No remote named `{remote}` in {repo_path}.")));
    };
    let host = desktop_packs_developer_forge_rs::port::parse_remote_url(url.clone())
        .ok()
        .and_then(|parsed| parsed["host"].as_str().map(str::to_owned));
    let kind = match config["forgeKind"].as_str() {
        Some(kind) => Some(kind.to_owned()),
        None => host
            .as_deref()
            .filter(|host| !host.is_empty())
            .and_then(|host| {
                desktop_packs_developer_forge_rs::port::guess_forge(host.to_owned()).ok()
            })
            .and_then(|guessed| guessed.as_str().map(str::to_owned)),
    };
    let Some(kind) = kind else {
        let named = host.clone().unwrap_or_else(|| url.clone());
        return Ok(found(
            Some(&url),
            host.as_deref(),
            None,
            false,
            false,
            None,
            Some(format!(
                "EO cannot tell whether {named} is GitHub or GitLab. Say which below — guessing from a self-hosted hostname is how work ends up on the wrong kind of server."
            )),
        ));
    };
    let cli = cli_for(&kind);
    let auth = cli::run_cli_within(
        cli,
        &["auth".to_owned(), "status".to_owned()],
        &repo_path,
        None,
        DETECT_TIMEOUT_MS,
    )
    .await;
    let template = super::template::find_template(
        &repo_path,
        &base_branch,
        &kind,
        config["forgeTemplatePath"].as_str(),
    )
    .await;
    let problem = if auth.not_found {
        Some(format!(
            "`{cli}` is not installed. EO opens pull requests through it. {}",
            cli::describe_searched_directories()
        ))
    } else if auth.ok {
        None
    } else {
        Some(format!("`{cli}` is not signed in: run `{cli} auth login`."))
    };
    Ok(found(
        Some(&url),
        host.as_deref(),
        Some(&kind),
        !auth.not_found,
        auth.ok,
        template.path.as_deref(),
        problem,
    ))
}

/// The `CLIS` row of a forge: its name, its CLI's name and binary, its public host, and where
/// the CLI is installed from.
fn clis(
    kind: &str,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
) {
    if kind == "gitlab" {
        (
            "GitLab",
            "GitLab CLI",
            "glab",
            "gitlab.com",
            "https://gitlab.com/gitlab-org/cli#installation",
        )
    } else {
        (
            "GitHub",
            "GitHub CLI",
            "gh",
            "github.com",
            "https://cli.github.com",
        )
    }
}

/// `forgeLine(repositoryId, name, found)`: one repository's line of the needs check.
pub fn forge_line(repository_id: &str, name: &str, found: &Value) -> Value {
    let key = format!("forge:{repository_id}");
    let check_again = json!({ "kind": "forge", "label": "Check again", "target": repository_id });
    let Some(kind) = found["kind"].as_str() else {
        let why = found["problem"].as_str().map_or_else(
            || format!("EO cannot tell whether {name} is on GitHub or GitLab."),
            str::to_owned,
        );
        let fix = if found["remoteUrl"].is_null() {
            check_again
        } else {
            json!({ "kind": "forgeKind", "label": "Say which", "target": repository_id })
        };
        return json!({
            "key": key,
            "line": format!("GitHub or GitLab CLI, for {name}"),
            "met": false,
            "why": why,
            "fix": fix,
        });
    };
    let (forge, cli_name, bin, public_host, install) = clis(kind);
    let line = format!("{cli_name} ({bin}) installed and signed in, for {name}");
    if found["cliInstalled"] != true {
        let mut fix = check_again;
        fix["link"] = json!({ "label": format!("Install {bin}"), "url": install });
        return json!({
            "key": key,
            "line": line,
            "met": false,
            "why": format!(
                "{name} is on {forge}, and EO opens its pull requests through the {cli_name}, {bin}, which is not installed on this machine. Install it, then check again. {}",
                cli::describe_searched_directories()
            ),
            "fix": fix,
        });
    }
    if found["authenticated"] != true {
        let login = match found["host"].as_str() {
            None => format!("{bin} auth login"),
            Some(host) if host == public_host => format!("{bin} auth login"),
            Some(host) => format!("{bin} auth login --hostname {host}"),
        };
        return json!({
            "key": key,
            "line": line,
            "met": false,
            "why": format!(
                "{bin} is installed but not signed in, so EO cannot open pull requests for {name}. In a terminal, run: {login}"
            ),
            "fix": check_again,
        });
    }
    json!({ "key": key, "line": line, "met": true, "why": null, "fix": null })
}

/// `forge.needs({ projectId })`: one line per git repository of the project, each from
/// `forge:detect`'s answer for it, or none where the project has no repository attached (the
/// card's line stands in, `forgeCardNeed`, which is the core's).
pub async fn needs(store: &Store, args: &Value) -> Result<Value, String> {
    let project_id = crate::answering::js_string(&args["projectId"]);
    let repositories = project_git_workspaces(store, &project_id).map_err(|thrown| thrown.0)?;
    let mut lines = Vec::new();
    for repository in &repositories {
        let id = repository["id"].as_str().unwrap_or_default();
        let name = repository["config"]["name"].as_str().unwrap_or_default();
        lines.push(forge_line(id, name, &detect(store, id).await?));
    }
    Ok(Value::Array(lines))
}

/// `Pack::answer_channel` for `forge:detect`.
pub fn answer_channel(
    store: &Rc<Store>,
    channel: &str,
    payload: Option<&Value>,
) -> Option<eo_core::core::supervisor::seams::LocalFuture<Value>> {
    if !CHANNELS.contains(&channel) {
        return None;
    }
    let parsed = repository_id(payload);
    let store = Rc::clone(store);
    let channel = channel.to_owned();
    Some(Box::pin(async move {
        let repository = match parsed {
            Ok(repository) => repository,
            Err(issues) => return refused(&channel, issues),
        };
        match detect(&store, &repository).await {
            Ok(data) => ok(data),
            Err(thrown) => {
                eprintln!("[eo-core] {channel} could not be answered: {thrown}");
                json!({ "ok": false, "error": { "message": "Internal error" } })
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_out_self_hosted_server_is_signed_in_to_by_name() {
        let found = json!({
            "remoteUrl": "git@git.example.com:a/b.git",
            "host": "git.example.com",
            "kind": "gitlab",
            "cliInstalled": true,
            "authenticated": false,
            "templatePath": null,
            "problem": "`glab` is not signed in: run `glab auth login`.",
        });
        let line = forge_line("r1", "shop", &found);
        assert_eq!(
            line["why"],
            "glab is installed but not signed in, so EO cannot open pull requests for shop. In a terminal, run: glab auth login --hostname git.example.com"
        );
        assert_eq!(line["fix"]["kind"], "forge");
    }

    #[test]
    fn an_unplaced_remote_is_answered_by_saying_which() {
        let found = json!({
            "remoteUrl": "https://git.example.com/a/b.git",
            "host": "git.example.com",
            "kind": null,
            "cliInstalled": false,
            "authenticated": false,
            "templatePath": null,
            "problem": null,
        });
        let line = forge_line("r1", "shop", &found);
        assert_eq!(line["fix"]["kind"], "forgeKind");
        assert_eq!(
            line["why"],
            "EO cannot tell whether shop is on GitHub or GitLab."
        );
    }
}
