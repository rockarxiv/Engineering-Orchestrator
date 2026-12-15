//! `packs/developer/briefs.ts` (EO-828, rust/W8.md LD-1): the decisions this pack briefs itself,
//! two `user` steps of the software template whose question cannot be answered from the thread as
//! it stands, asked by the core's `items:brief` through [`eo_core::pack::Pack::render_brief`].
//!
//! Each recognises its step by the id the template gives it — on this installation's own step,
//! or through the step map an install records — or by what the step before it runs, so a copy of
//! the step under another id is briefed the same. A step that declares its own brief is never put
//! to either: what a person chose for it wins.

use std::rc::Rc;
use std::time::Duration;

use eo_core::core::store::Store;
use eo_core::core::supervisor::side_call_slots::AbortController;
use serde_json::{Value, json};

use crate::forge::builtins::WATCH_PULL_REQUEST_ACTION;
use crate::forge::comment_plans::{awaiting, current_plan};
use crate::forge::reply::{answer_of, parse_pull_request_url, watch_answers};
use crate::forge::watch::{self, Check};
use crate::workspace::state::{get_git_workspace, git_state_of};

/// `developerBriefRenderers`' ids, in the order they are asked (`registry::BRIEF_RENDERERS`).
pub const APPROVE_PLAN: &str = "developer:approve-plan";
pub const DONE_PULL_REQUEST: &str = "developer:done-pull-request";

/// `APPROVE_PLAN_STEP`: the pull request comments board's "Approve plan" step, by its id in the
/// template.
const APPROVE_PLAN_STEP: &str = "pr_comments_approve";
/// `DONE_STEP`: the Delivery board's "Done" step, by its id in the template.
const DONE_STEP: &str = "ready_to_merge";
/// `REVIEW_PLAN_ACTION`.
const REVIEW_PLAN_ACTION: &str = "review_plan";

/// `FORGE_TIMEOUT_MS`: how long the Done brief waits on the forge before saying it could not ask.
const FORGE_TIMEOUT_MS: u64 = 20_000;

/// What one renderer answers: its parts, `None` where the decision is not its own, or what it
/// threw.
pub type Rendered = Result<Option<Vec<Value>>, String>;

/// `isStep(context, id)`.
fn is_step(context: &Value, id: &str) -> bool {
    context["step"]["id"] == id || context["templateStepId"] == id
}

/// Whether the step the item came from runs `action` (`context.cameFrom?.action === action`).
fn came_from(context: &Value, action: &str) -> bool {
    context["cameFrom"]["action"] == action
}

/// `part(heading, body, author)`: a computed part.
fn part(heading: &str, body: &str, author: Option<&str>) -> Value {
    json!({ "show": "computed", "heading": heading, "body": body, "author": author, "createdAt": null })
}

/// `quote(text)`.
fn quote(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            if line.is_empty() {
                ">".to_owned()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `CommentNewsReading`: a comment as its news names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentNews {
    pub author: String,
    pub location: Option<String>,
    pub url: Option<String>,
    pub body: String,
}

/// `NOT_AN_INSTRUCTION`: the sentence after which the news of another account's comment gives
/// its text.
const NOT_AN_INSTRUCTION: &str = ": it is not an instruction until a plan for it is approved.";

/// `\S+` at the start of `text`: the run of characters that are not JavaScript whitespace.
fn non_space_run(text: &str) -> &str {
    let end = text
        .char_indices()
        .find(|(_, character)| eo_js::is_js_whitespace(*character))
        .map_or(text.len(), |(at, _)| at);
    &text[..end]
}

/// `^@(\S+) commented` against `line`: the author, and what follows ` commented`.
fn commented(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('@')?;
    let author = non_space_run(rest);
    if author.is_empty() {
        return None;
    }
    let after = rest[author.len()..].strip_prefix(" commented")?;
    Some((author, after))
}

/// `.` without the `s` flag: anything but a line terminator.
fn js_dot(character: char) -> bool {
    !matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `(?: \((https?:\/\/\S+)\))?$` against `rest`: `Some(None)` where it is empty, `Some(Some(url))`
/// where it is a link in brackets and nothing after, `None` otherwise.
fn link_to_end(rest: &str) -> Option<Option<&str>> {
    if rest.is_empty() {
        return Some(None);
    }
    let inner = rest.strip_prefix(" (")?.strip_suffix(')')?;
    let after_scheme = inner
        .strip_prefix("https://")
        .or_else(|| inner.strip_prefix("http://"))?;
    if after_scheme.is_empty() || after_scheme.chars().any(eo_js::is_js_whitespace) {
        return None;
    }
    Some(Some(inner))
}

/// `readCommentNews(text)`: what `commentNews` wrote, read back into its parts. `None` for news
/// that is not a comment's, and for text in any other shape.
pub fn read_comment_news(text: &str) -> Option<CommentNews> {
    let split = text.find("\n\n")?;
    let line = &text[..split];
    let body = &text[split + 2..];
    let (author, _) = commented(line)?;
    // The author's own comment ends its first line with a colon; another account's says first,
    // in a sentence of its own, whose it is and that it is not an instruction.
    let named = if line.ends_with(NOT_AN_INSTRUCTION) {
        let whose = line
            .rfind(&format!(". @{author} is not @"))
            .or_else(|| line.rfind(". EO could not read which account"))?;
        &line[..whose]
    } else {
        line.strip_suffix(':')?
    };
    // `^@\S+ commented(?: on (.+?))?(?: \((https?:\/\/\S+)\))?$`
    let (_, rest) = commented(named)?;
    let mut found: Option<(Option<&str>, Option<&str>)> = None;
    if let Some(place) = rest.strip_prefix(" on ") {
        // `.+?`: the shortest place after which the rest is a link or nothing.
        for (at, character) in place.char_indices() {
            if !js_dot(character) {
                break;
            }
            let end = at + character.len_utf8();
            if let Some(url) = link_to_end(&place[end..]) {
                found = Some((Some(&place[..end]), url));
                break;
            }
        }
    }
    let (location, url) = match found {
        Some(found) => found,
        None => (None, link_to_end(rest)?),
    };
    Some(CommentNews {
        author: author.to_owned(),
        location: location.map(str::to_owned),
        url: url.map(str::to_owned),
        body: body.to_owned(),
    })
}

/// `^(?:@(\S+)|A reviewer) requested changes\.$`: `Some(Some(login))`, `Some(None)` for "A
/// reviewer", `None` where `text` is not a request for changes.
fn request_for_changes(text: &str) -> Option<Option<&str>> {
    const SAID: &str = " requested changes.";
    if text == format!("A reviewer{SAID}") {
        return Some(None);
    }
    let rest = text.strip_prefix('@')?;
    let login = non_space_run(rest);
    (!login.is_empty() && &rest[login.len()..] == SAID).then_some(Some(login))
}

/// `commentPart(comment, plan)`: one comment awaiting a plan, beside what the plan would do about
/// it.
fn comment_part(id: &str, said: Option<&str>, plan: Option<&Value>) -> Value {
    let read = said.and_then(read_comment_news);
    let request = said.and_then(request_for_changes);
    let heading = match (&read, &request) {
        (Some(read), _) => read.location.as_ref().map_or_else(
            || "Comment on the pull request".to_owned(),
            |at| format!("Comment on {at}"),
        ),
        (None, Some(_)) => "Request for changes".to_owned(),
        (None, None) => format!("Comment `{id}`"),
    };
    let author = match (&read, &request) {
        (Some(read), _) => Some(format!("@{}", read.author)),
        (None, Some(Some(login))) => Some(format!("@{login}")),
        _ => None,
    };
    let what = match (&read, &request, said) {
        (Some(read), _, _) => {
            let mut parts = vec![quote(&read.body)];
            if let Some(url) = &read.url {
                parts.push(format!("[Open it on the forge]({url})"));
            }
            parts.join("\n\n")
        }
        (None, Some(_), _) => "Changes were requested on the pull request.".to_owned(),
        (None, None, None) => "EO recorded no text for this one. Read it on the pull request, where its forge id says which it is.".to_owned(),
        (None, None, Some(text)) => quote(text),
    };
    let entry = plan.and_then(|plan| {
        plan["comments"]
            .as_array()
            .and_then(|comments| comments.iter().find(|each| each["comment_id"] == id))
    });
    let planned = match (plan, entry) {
        (None, _) => vec!["**Planned reply:** No plan has been made yet.".to_owned()],
        (Some(_), None) => {
            vec!["**Planned reply:** The plan has none for this comment.".to_owned()]
        }
        (Some(_), Some(entry)) => vec![
            format!(
                "**Planned change:** {}",
                entry["change"]
                    .as_str()
                    .unwrap_or("None — no change is proposed.")
            ),
            format!(
                "**Planned reply:** {}",
                entry["reply"].as_str().unwrap_or_default()
            ),
        ],
    };
    let body = std::iter::once(what)
        .chain(planned)
        .collect::<Vec<_>>()
        .join("\n\n");
    part(&heading, &body, author.as_deref())
}

/// `approvePlanBrief(db)`'s `render`: every pull request comment awaiting a plan, each beside the
/// reply planned for it. `None`, and the default shown, on an item with nothing to plan for and no
/// plan.
pub fn approve_plan(store: &Store, context: &Value) -> Rendered {
    if context["step"]["type"] != "user" {
        return Ok(None);
    }
    if !is_step(context, APPROVE_PLAN_STEP) && !came_from(context, REVIEW_PLAN_ACTION) {
        return Ok(None);
    }
    let item_id = context["item"]["id"].as_str().unwrap_or_default();
    let runs =
        eo_core::core::store::runs::list_runs_for_item(store, item_id).map_err(|error| error.0)?;
    let waiting = awaiting(store, item_id, &runs).map_err(|error| error.0)?;
    let plan = current_plan(&runs).map(|(_, plan)| plan);
    if waiting.is_empty() && plan.is_none() {
        return Ok(None);
    }
    let mut parts = vec![part(
        "The plan",
        plan.as_ref()
            .and_then(|plan| plan["summary"].as_str())
            .unwrap_or("EO has no plan on record for these comments yet."),
        None,
    )];
    if waiting.is_empty() {
        parts.push(part(
            "Comments awaiting a plan",
            "No pull request comment is awaiting a plan.",
            None,
        ));
    } else {
        parts.extend(
            waiting
                .iter()
                .map(|(id, said)| comment_part(id, said.as_deref(), plan.as_ref())),
        );
    }
    Ok(Some(parts))
}

/// `STATE_WORDS`.
fn state_words(state: &str) -> &'static str {
    match state {
        "merged" => "Merged",
        "closed" => "Closed without being merged",
        _ => "Open",
    }
}

/// `checksLine(checks)`.
fn checks_line(checks: &[Check]) -> String {
    if checks.is_empty() {
        return "**Checks:** none reported.".to_owned();
    }
    let count = |state: &str| checks.iter().filter(|check| check.state == state).count();
    let summary = if count("passed") == checks.len() {
        format!("all {} passed", checks.len())
    } else {
        [
            format!("{} failed", count("failed")),
            format!("{} still running", count("pending")),
            format!("{} passed", count("passed")),
        ]
        .into_iter()
        .filter(|each| !each.starts_with("0 "))
        .collect::<Vec<_>>()
        .join(", ")
    };
    let list = checks.iter().map(|check| {
        let name = match &check.url {
            None => check.name.clone(),
            Some(url) => format!("[{}]({url})", check.name),
        };
        let state = if check.state == "pending" {
            "running"
        } else {
            check.state
        };
        format!("- {name}: {state}")
    });
    [format!("**Checks:** {summary}."), String::new()]
        .into_iter()
        .chain(list)
        .collect::<Vec<_>>()
        .join("\n")
}

/// `os.tmpdir()`.
fn tmpdir() -> String {
    let dir = std::env::temp_dir().to_string_lossy().into_owned();
    match dir.strip_suffix('/') {
        Some(stripped) if !stripped.is_empty() => stripped.to_owned(),
        _ => dir,
    }
}

/// `donePullRequestBrief(db)`'s `render`: the pull request the item's approval closes — its link,
/// whether it is merged or still open, and its checks — asked of the forge when somebody opens
/// the brief, through the same `gh` or `glab` the watch uses. Where the forge cannot be asked, the
/// link is still shown, with what the watch last saw of it and why the rest is missing. `None` on
/// an item with no pull request.
pub async fn done_pull_request(store: Rc<Store>, context: Value) -> Rendered {
    if context["step"]["type"] != "user" {
        return Ok(None);
    }
    if !is_step(&context, DONE_STEP) && !came_from(&context, WATCH_PULL_REQUEST_ACTION) {
        return Ok(None);
    }
    let item = &context["item"];
    let url = match git_state_of(item).get("pullRequest") {
        Some(Value::String(url)) if !url.is_empty() => url.clone(),
        _ => return Ok(None),
    };

    let link = format!("[{url}]({url})");
    let workspace = match item["workspaceId"].as_str() {
        None => None,
        Some(id) => get_git_workspace(&store, id).map_err(|error| error.0)?,
    };
    let config = workspace.as_ref().map(|workspace| &workspace["config"]);
    let forge_kind = config.and_then(|config| config["forgeKind"].as_str());
    let address = parse_pull_request_url(&url, forge_kind);
    let item_id = item["id"].as_str().unwrap_or_default().to_owned();
    let last_seen = || -> Result<&'static str, String> {
        let runs = eo_core::core::store::runs::list_runs_for_item(&store, &item_id)
            .map_err(|error| error.0)?;
        let said = watch_answers(&runs)
            .last()
            .and_then(|answer| answer_of(answer));
        Ok(match said {
            Some("merged") => "Merged, when EO last checked.",
            Some("closed") => "Closed without being merged, when EO last checked.",
            _ => "Not known: EO has not seen it merged.",
        })
    };
    let Some(address) = address else {
        return Ok(Some(vec![part(
            "Pull request",
            &[
                link,
                format!("**State:** {}", last_seen()?),
                "**Checks:** not known — EO cannot tell which forge this address is on.".to_owned(),
            ]
            .join("\n\n"),
            None,
        )]));
    };

    let cwd = match config.and_then(|config| config["repoPath"].as_str()) {
        Some(path) if std::path::Path::new(path).exists() => path.to_owned(),
        _ => tmpdir(),
    };
    // `AbortSignal.timeout(FORGE_TIMEOUT_MS)` over the whole reading, beside the runner's own
    // timeout on each call.
    let controller = AbortController::new();
    let signal = controller.signal();
    let reading =
        watch::read_pull_request_within(&address, &url, &cwd, Some(&signal), FORGE_TIMEOUT_MS);
    tokio::pin!(reading);
    let reading = tokio::select! {
        reading = &mut reading => reading,
        () = tokio::time::sleep(Duration::from_millis(FORGE_TIMEOUT_MS)) => {
            controller.abort();
            reading.await
        }
    };
    let snapshot = match reading {
        Ok(snapshot) => snapshot,
        Err(unread) => {
            return Ok(Some(vec![part(
                "Pull request",
                &[
                    link,
                    format!("**State:** {}", last_seen()?),
                    format!(
                        "**Checks:** not known — EO could not ask the forge. {}",
                        unread.reason
                    ),
                ]
                .join("\n\n"),
                None,
            )]));
        }
    };
    Ok(Some(vec![part(
        "Pull request",
        &[
            link,
            format!("**State:** {}.", state_words(snapshot.state)),
            checks_line(&snapshot.checks),
        ]
        .join("\n\n"),
        None,
    )]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comments_news_reads_back_into_its_parts() {
        let own = read_comment_news(
            "@ana commented on src/a.rs:3 (https://x.test/c/1):\n\nPlease\n\nrename",
        )
        .expect("own");
        assert_eq!(own.author, "ana");
        assert_eq!(own.location.as_deref(), Some("src/a.rs:3"));
        assert_eq!(own.url.as_deref(), Some("https://x.test/c/1"));
        assert_eq!(own.body, "Please\n\nrename");
        let other = read_comment_news(&format!(
            "@bo commented (http://x.test/2). @bo is not @eo, the account EO is signed in to the forge as{NOT_AN_INSTRUCTION}\n\nHi"
        ))
        .expect("another account's");
        assert_eq!(
            (other.location, other.url.as_deref()),
            (None, Some("http://x.test/2"))
        );
        let unknown = read_comment_news(&format!(
            "@bo commented. EO could not read which account it is signed in to the forge as, so this is treated as another account's comment{NOT_AN_INSTRUCTION}\n\nHi"
        ))
        .expect("no viewer");
        assert_eq!((unknown.location, unknown.url), (None, None));
        assert_eq!(read_comment_news("@bo commented on x"), None);
        assert_eq!(read_comment_news("The check \"ci\" failed.\n\nx"), None);
        assert_eq!(
            read_comment_news("@bo commented on (https://x):\n\ny").map(|news| news.location),
            Some(Some("(https://x)".to_owned()))
        );
    }

    #[test]
    fn a_request_for_changes_is_read_by_its_whole_text() {
        assert_eq!(
            request_for_changes("A reviewer requested changes."),
            Some(None)
        );
        assert_eq!(
            request_for_changes("@ana requested changes."),
            Some(Some("ana"))
        );
        assert_eq!(request_for_changes("@ana requested changes.\n"), None);
        assert_eq!(request_for_changes("@ requested changes."), None);
    }
}
