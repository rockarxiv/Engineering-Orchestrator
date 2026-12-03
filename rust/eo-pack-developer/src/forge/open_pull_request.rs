//! `forge/openPullRequest.ts`: opening one pull request (F-06). Everything runs in the repository,
//! never the worktree, and in the order push, look, create, look again: looking before creating
//! stops a second pull request after a crash, and looking after reads the URL back as a fact
//! (invariant 5) rather than scraping it out of the command's chatter.

use std::future::Future;
use std::pin::Pin;

use eo_core::core::supervisor::side_call_slots::AbortSignal;

use super::body::{self, PullRequestFacts};
use super::cli::{self, CreatePullRequestArgs};
use super::errors::{classify_forge_error, missing_cli};
use super::template::find_template;
use crate::workspace::git::{self, PushDestination, PushOutcome};
use crate::workspace::merge_state::{MergeState, normalise_forge_state};

/// A future that may borrow what it was made from.
pub type Local<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// `OwnPushLease`: what came of pushing over EO's own last push (EO-910).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnPushLease {
    Pushed,
    Refused,
    Failed(String),
}

/// `onPushed` and `onDiverged`, which the caller answers on its item.
pub trait PushHooks {
    /// Told the commit a push put on the remote branch, before anything after it can fail.
    fn pushed<'a>(
        &'a self,
        commit: &'a str,
        destination: Option<&'a PushDestination>,
    ) -> Local<'a, ()>;
    /// Asked when the push is rejected as diverged, before that is reported.
    fn diverged(&self) -> Local<'_, OwnPushLease>;
}

/// `OpenPullRequestInput`.
pub struct OpenPullRequestInput<'a> {
    pub repo_path: &'a str,
    pub branch: &'a str,
    pub base_branch: &'a str,
    /// What `base_branch` resolves to as a local ref.
    pub base_ref: &'a str,
    pub remote: &'a str,
    /// None asks EO to work it out from the remote's host.
    pub forge_kind: Option<&'a str>,
    pub draft: bool,
    pub template_path: Option<&'a str>,
    pub agent_body: Option<&'a str>,
    pub implement_summary: Option<&'a str>,
    pub item_body: Option<&'a str>,
    pub facts: &'a PullRequestFacts,
    pub signal: Option<&'a AbortSignal>,
    /// Adopt only a pull request the forge says is still open (EO-445).
    pub only_adopt_open: bool,
    pub reviewers: &'a [String],
    pub hooks: &'a dyn PushHooks,
}

/// `ReviewerRequest`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewerRequest {
    pub requested: Vec<String>,
    pub refused: Vec<(String, String)>,
    pub author: Option<String>,
}

/// `OpenPullRequestResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenPullRequestResult {
    pub ok: bool,
    pub url: Option<String>,
    pub adopted: bool,
    pub fallback_body: bool,
    pub ambiguous_templates: Option<Vec<String>>,
    pub final_: bool,
    pub diverged: bool,
    pub error: String,
    pub reviewers: Option<ReviewerRequest>,
}

fn fail(error: String, final_: bool) -> OpenPullRequestResult {
    OpenPullRequestResult {
        error,
        final_,
        ..OpenPullRequestResult::default()
    }
}

/// `openPullRequest(input)`.
pub async fn open_pull_request(input: &OpenPullRequestInput<'_>) -> OpenPullRequestResult {
    let (repo_path, branch, base_ref, remote) =
        (input.repo_path, input.branch, input.base_ref, input.remote);

    // 1. The branch is the deliverable.
    if !git::branch_exists(repo_path, branch).await {
        return fail(
            format!(
                "The branch `{branch}` no longer exists in {}, so there is nothing to open a pull request for.",
                git::code_span(repo_path)
            ),
            true,
        );
    }

    // 2. An empty branch would open an empty pull request.
    match git::commits_ahead(repo_path, base_ref, branch).await {
        Err(error) => {
            return fail(
                format!(
                    "EO could not count what `{branch}` has beyond `{base_ref}`, so it did not open a pull request it cannot vouch for: {}",
                    git::code_span(&error)
                ),
                false,
            );
        }
        Ok(0.0) => {
            return fail(
                format!("`{branch}` has no commits that `{base_ref}` does not already have."),
                true,
            );
        }
        Ok(_) => {}
    }

    // 3. Where it goes, and which forge that is.
    let Ok(url) = git::remote_url(repo_path, remote).await else {
        return fail(
            format!(
                "No remote named `{remote}` in {}. The work is committed locally — add a remote, or turn this off in Settings.",
                git::code_span(repo_path)
            ),
            true,
        );
    };
    let host = body::remote_host(&url);
    let forge = match input.forge_kind {
        Some(kind) => Some(kind.to_owned()),
        None => body::guess_forge(host.as_deref().unwrap_or_default()),
    };
    let Some(forge) = forge else {
        return fail(
            match host.filter(|host| !host.is_empty()) {
                Some(host) => format!(
                    "EO does not know whether `{host}` is GitHub or GitLab. Self-hosted hostnames are arbitrary, and guessing from one is how a merge request ends up on the wrong kind of server — say which it is in Settings → Forge."
                ),
                None => format!(
                    "EO could not tell which forge `{url}` is — say which it is in Settings → Forge."
                ),
            },
            true,
        );
    };
    let cli = cli::cli_for(&forge);

    // 4. Publish. Never forced here.
    match git::push_branch(repo_path, remote, branch, None, input.signal).await {
        PushOutcome::Refused {
            error, diverged, ..
        } => {
            let classified = classify_forge_error(&error);
            let lease = if classified.diverged && diverged {
                input.hooks.diverged().await
            } else {
                OwnPushLease::Refused
            };
            match lease {
                OwnPushLease::Failed(error) => {
                    let failed = classify_forge_error(&error);
                    return fail(failed.message, failed.final_);
                }
                OwnPushLease::Refused => {
                    return OpenPullRequestResult {
                        diverged: classified.diverged,
                        ..fail(classified.message, classified.final_)
                    };
                }
                OwnPushLease::Pushed => {}
            }
        }
        PushOutcome::Pushed {
            updated: Some(commit),
            destination,
        } => input.hooks.pushed(&commit, destination.as_ref()).await,
        PushOutcome::Pushed { updated: None, .. } => {}
    }

    // 5. Is one already open?
    let existing = cli::run_cli(
        cli,
        &cli::find_args(&forge, branch, false),
        repo_path,
        input.signal,
    )
    .await;
    if !existing.ok {
        let classified = if existing.not_found {
            missing_cli(cli)
        } else {
            classify_forge_error(&existing.error)
        };
        return fail(classified.message, classified.final_);
    }
    if let Some(already) = cli::parse_find(&forge, &existing.stdout)
        && !(input.only_adopt_open
            && normalise_forge_state(&already.state) != Some(MergeState::Open))
    {
        return OpenPullRequestResult {
            ok: true,
            url: Some(already.url),
            adopted: true,
            ..OpenPullRequestResult::default()
        };
    }

    // 6. What it will say.
    let template = find_template(repo_path, base_ref, &forge, input.template_path).await;
    let written = body::body(
        input.agent_body,
        template.body.as_deref(),
        input.implement_summary,
        input.item_body,
        input.facts,
    );

    // 7. Create it.
    let directory = match git::make_temp_directory("eo-pr-") {
        Ok(directory) => directory,
        Err(error) => return fail(error, false),
    };
    let body_file = format!("{directory}/body.md");
    let created = async {
        if let Err(error) = std::fs::write(&body_file, &written.text) {
            return fail(git::node_fs_message(&error, "open", &body_file), false);
        }
        let title = body::title(input.facts);
        let created = cli::run_cli(
            cli,
            &cli::create_args(
                &forge,
                &CreatePullRequestArgs {
                    branch,
                    base: input.base_branch,
                    title: &title,
                    body_file: &body_file,
                    body: &written.text,
                    draft: input.draft,
                },
            ),
            repo_path,
            input.signal,
        )
        .await;
        if !created.ok {
            let classified = if created.not_found {
                missing_cli(cli)
            } else {
                classify_forge_error(&created.error)
            };
            return OpenPullRequestResult {
                ambiguous_templates: template.ambiguous.clone(),
                ..fail(classified.message, classified.final_)
            };
        }

        // 8. Read the URL back rather than trusting what create printed.
        let read_back = cli::run_cli(
            cli,
            &cli::find_args(&forge, branch, !input.reviewers.is_empty()),
            repo_path,
            input.signal,
        )
        .await;
        let found = if read_back.ok {
            cli::parse_find(&forge, &read_back.stdout)
        } else {
            None
        };
        let url = match &found {
            Some(found) => Some(found.url.clone()),
            None => last_url_in(&created.stdout),
        };

        // 9. Who reviews it, in a command of its own.
        let requested = if input.reviewers.is_empty() {
            None
        } else {
            Some(
                request_reviewers(
                    input,
                    &forge,
                    url.as_deref(),
                    found.as_ref().and_then(|found| found.author.clone()),
                )
                .await,
            )
        };
        OpenPullRequestResult {
            ok: true,
            url,
            fallback_body: written.fallback,
            ambiguous_templates: template.ambiguous.clone(),
            reviewers: requested,
            ..OpenPullRequestResult::default()
        }
    }
    .await;
    let _ = std::fs::remove_dir_all(&directory);
    created
}

/// `requestReviewers(input, cli, commands, url, author, reviewers)`: all of them in one command,
/// and where the forge refuses that, one command per reviewer so each refusal is attributed.
async fn request_reviewers(
    input: &OpenPullRequestInput<'_>,
    forge: &str,
    url: Option<&str>,
    author: Option<String>,
) -> ReviewerRequest {
    let cli = cli::cli_for(forge);
    let is_author = |reviewer: &String| {
        author
            .as_ref()
            .is_some_and(|author| reviewer.to_lowercase() == author.to_lowercase())
    };
    let asking: Vec<String> = input
        .reviewers
        .iter()
        .filter(|reviewer| !is_author(reviewer))
        .cloned()
        .collect();
    let mut outcome = ReviewerRequest {
        author: input
            .reviewers
            .iter()
            .find(|reviewer| is_author(reviewer))
            .cloned(),
        ..ReviewerRequest::default()
    };
    if asking.is_empty() {
        return outcome;
    }
    let Some(url) = url else {
        let reason = "EO could not read the pull request back after creating it, so it had nothing to ask the forge about.";
        outcome.refused = asking
            .into_iter()
            .map(|reviewer| (reviewer, reason.to_owned()))
            .collect();
        return outcome;
    };
    let ask = async |group: &[String]| -> Result<(), String> {
        let Some(args) = cli::request_reviewers_args(forge, url, group) else {
            return Err(format!(
                "EO could not tell which pull request {url} is, so it could not name it to `{cli}`."
            ));
        };
        let answered = cli::run_cli(cli, &args, input.repo_path, input.signal).await;
        if answered.ok {
            return Ok(());
        }
        let said = eo_core::ported::js_trim(&answered.error);
        Err(if said.is_empty() {
            format!("`{cli}` refused without saying why.")
        } else {
            said.to_owned()
        })
    };
    match ask(&asking).await {
        Ok(()) => {
            outcome.requested = asking;
            return outcome;
        }
        Err(reason) if asking.len() == 1 => {
            outcome.refused = vec![(asking[0].clone(), reason)];
            return outcome;
        }
        Err(_) => {}
    }
    for reviewer in asking {
        match ask(std::slice::from_ref(&reviewer)).await {
            Ok(()) => outcome.requested.push(reviewer),
            Err(reason) => outcome.refused.push((reviewer, reason)),
        }
    }
    outcome
}

/// `lastUrlIn(stdout)`: `/https?:\/\/[^\s"'`,)\]}<>]+/g`'s last match.
fn last_url_in(stdout: &str) -> Option<String> {
    let stop = |c: char| eo_js::is_js_whitespace(c) || "\"'`,)]}<>".contains(c);
    let mut last = None;
    let mut rest = stdout;
    let mut offset = 0;
    while let Some(at) = rest.find("http") {
        let start = offset + at;
        let tail = &stdout[start..];
        let after = tail
            .strip_prefix("https://")
            .or_else(|| tail.strip_prefix("http://"));
        let step = match after {
            Some(after) => {
                let length = after.find(stop).unwrap_or(after.len());
                if length > 0 {
                    let end = tail.len() - after.len() + length;
                    last = Some(tail[..end].to_owned());
                    end
                } else {
                    4
                }
            }
            None => 4,
        };
        offset = start + step;
        rest = &stdout[offset..];
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_url_is_read_as_the_typescript_reads_it() {
        assert_eq!(
            last_url_in(r#"[{"url":"https://github.com/acme/api/pull/7","state":"OPEN"}]"#)
                .as_deref(),
            Some("https://github.com/acme/api/pull/7")
        );
        assert_eq!(
            last_url_in("Creating…\nhttps://a/1\nhttps://a/2\n").as_deref(),
            Some("https://a/2")
        );
        assert_eq!(last_url_in("nothing here http://"), None);
    }
}
