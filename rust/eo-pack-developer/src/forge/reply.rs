//! `forge/replyOnPullRequest.ts` (EO-761): the replies owed on an item's pull request, read off
//! its runs, and posting them through the same `gh` and `glab` the watch reads with — with the
//! parts of `watchPullRequest.ts` and `commentPlans.ts` a reply reads, which P2b's watch extends.

use eo_core::core::store::{Outcome, Store};
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use eo_js::is_js_whitespace;
use serde_json::{Value, json};

use super::cli::{CliResult, cli_for, run_cli};
use crate::workspace::reference_checkouts::encode_uri_component;

/// `REPLY_ON_PULL_REQUEST_ACTION`.
pub const REPLY_ON_PULL_REQUEST_ACTION: &str = "reply_on_pull_request";
const WATCH_PULL_REQUEST_ACTION: &str = "watch_pull_request";
const PLAN_COMMENT_RESPONSE_ACTION: &str = "plan_comment_response";

/// `PAGE_SIZE`.
pub const PAGE_SIZE: usize = 100;
/// `MAX_PAGES`.
pub const MAX_PAGES: usize = 30;

// ── watchPullRequest.ts: what a reply reads of it ──────────────────────

/// `forgeCommentId`.
pub mod forge_comment_id {
    pub fn review(id: &str) -> String {
        format!("review:{id}")
    }
    pub fn line_comment(id: &str) -> String {
        format!("review-comment:{id}")
    }
    pub fn conversation_comment(id: &str) -> String {
        format!("issue-comment:{id}")
    }
    pub fn note(id: &str) -> String {
        format!("note:{id}")
    }
}

/// `changesRequestedNewsId(requestId)`.
pub fn changes_requested_news_id(request_id: &str) -> String {
    format!("changes-requested:{request_id}")
}

/// `replyMark(answers)`.
pub fn reply_mark(answers: &[String]) -> String {
    format!("<!-- eo-reply-to: {} -->", answers.join(" "))
}

const MARK_OPEN: &str = "<!-- eo-reply-to: ";
const MARK_CLOSE: &str = " -->";

/// `markedReplyTo(body)`: `/<!-- eo-reply-to: ([^>]*?) -->/`, its ids split on whitespace.
pub fn marked_reply_to(body: &str) -> Option<Vec<String>> {
    let mut from = 0;
    while let Some(at) = body[from..].find(MARK_OPEN) {
        let start = from + at + MARK_OPEN.len();
        let rest = &body[start..];
        let closed = rest.find(MARK_CLOSE);
        let bracket = rest.find('>');
        if let Some(close) = closed
            && bracket.is_none_or(|bracket| bracket >= close + MARK_CLOSE.len() - 1)
        {
            let ids = rest[..close]
                .split(is_js_whitespace)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
            return Some(ids);
        }
        from = from + at + 1;
    }
    None
}

/// `PullRequestAddress`.
#[derive(Debug, Clone, PartialEq)]
pub enum PullRequestAddress {
    GitHub {
        host: String,
        owner: String,
        repo: String,
        number: f64,
    },
    GitLab {
        host: String,
        project: String,
        iid: f64,
    },
}

impl PullRequestAddress {
    pub fn forge(&self) -> &'static str {
        match self {
            Self::GitHub { .. } => "github",
            Self::GitLab { .. } => "gitlab",
        }
    }

    pub fn host(&self) -> &str {
        match self {
            Self::GitHub { host, .. } | Self::GitLab { host, .. } => host,
        }
    }
}

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `(?:[/?#].*)?$`.
fn tail_matches(rest: &str) -> bool {
    match rest.chars().next() {
        None => true,
        Some('/' | '?' | '#') => !rest.chars().any(is_line_terminator),
        Some(_) => false,
    }
}

/// `^https?:\/\/([^/\s]+)\/`, case-insensitive: the host, and what follows its slash.
fn scheme_and_host(url: &str) -> Option<(&str, &str)> {
    let lower = url.get(..8).map(str::to_ascii_lowercase);
    let rest = if lower.as_deref() == Some("https://") {
        &url[8..]
    } else if url.get(..7).map(str::to_ascii_lowercase).as_deref() == Some("http://") {
        &url[7..]
    } else {
        return None;
    };
    let end = rest.find(|c: char| c == '/' || is_js_whitespace(c))?;
    if end == 0 || !rest[end..].starts_with('/') {
        return None;
    }
    Some((&rest[..end], &rest[end + 1..]))
}

/// The ASCII digits at the start of `text`, and what follows.
fn leading_digits(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    text.split_at(end)
}

fn parse_gitlab(url: &str) -> Option<(String, String, f64)> {
    let (host, rest) = scheme_and_host(url)?;
    const SEPARATOR: &str = "/-/merge_requests/";
    let lower = rest.to_ascii_lowercase();
    let mut from = 1;
    while let Some(at) = lower.get(from..).and_then(|tail| tail.find(SEPARATOR)) {
        let at = from + at;
        let project = &rest[..at];
        if project.chars().any(is_line_terminator) {
            return None;
        }
        let (digits, tail) = leading_digits(&rest[at + SEPARATOR.len()..]);
        if !digits.is_empty() && tail_matches(tail) {
            return Some((
                host.to_lowercase(),
                project.to_owned(),
                eo_js::string_to_number(digits),
            ));
        }
        from = at + 1;
    }
    None
}

fn parse_github(url: &str) -> Option<(String, String, String, f64)> {
    let (host, rest) = scheme_and_host(url)?;
    let segment = |text: &str| -> Option<usize> {
        let end = text.find(|c: char| c == '/' || is_js_whitespace(c))?;
        (end > 0 && text[end..].starts_with('/')).then_some(end)
    };
    let owner_end = segment(rest)?;
    let owner = &rest[..owner_end];
    let after_owner = &rest[owner_end + 1..];
    let repo_end = segment(after_owner)?;
    let repo = &after_owner[..repo_end];
    let after_repo = &after_owner[repo_end + 1..];
    if after_repo.get(..5).map(str::to_ascii_lowercase).as_deref() != Some("pull/") {
        return None;
    }
    let (digits, tail) = leading_digits(&after_repo[5..]);
    if digits.is_empty() || !tail_matches(tail) {
        return None;
    }
    Some((
        host.to_lowercase(),
        owner.to_owned(),
        repo.to_owned(),
        eo_js::string_to_number(digits),
    ))
}

/// `parsePullRequestUrl(url, forge)`.
pub fn parse_pull_request_url(url: &str, forge: Option<&str>) -> Option<PullRequestAddress> {
    let trimmed = eo_core::ported::js_trim(url);
    if forge != Some("github")
        && let Some((host, project, iid)) = parse_gitlab(trimmed)
    {
        return Some(PullRequestAddress::GitLab { host, project, iid });
    }
    if forge != Some("gitlab")
        && let Some((host, owner, repo, number)) = parse_github(trimmed)
    {
        return Some(PullRequestAddress::GitHub {
            host,
            owner,
            repo,
            number,
        });
    }
    None
}

/// `pageOf(path, page)`.
pub fn page_of(path: &str, page: usize) -> String {
    format!(
        "{path}{}per_page={PAGE_SIZE}&page={page}",
        if path.contains('?') { "&" } else { "?" }
    )
}

/// `GITHUB_VIEW_FIELDS`.
pub const GITHUB_VIEW_FIELDS: &str = "state,mergeable,mergeStateStatus,reviewDecision,headRefOid";

fn number(value: f64) -> String {
    eo_js::number_to_string(value)
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

/// The `GITHUB_WATCH_COMMANDS` and `GITLAB_WATCH_COMMANDS` a reply asks with.
pub mod watch_commands {
    use super::{
        GITHUB_VIEW_FIELDS, PullRequestAddress, encode_uri_component, number, page_of, strings,
    };

    /// `GITHUB_WATCH_COMMANDS.view(url)`.
    pub fn github_view(url: &str) -> Vec<String> {
        strings(&["pr", "view", url, "--json", GITHUB_VIEW_FIELDS])
    }

    fn github_api(address: &PullRequestAddress, path: &str, page: usize) -> Vec<String> {
        let PullRequestAddress::GitHub {
            host, owner, repo, ..
        } = address
        else {
            return Vec::new();
        };
        strings(&[
            "api",
            "--hostname",
            host,
            &page_of(&format!("repos/{owner}/{repo}/{path}"), page),
        ])
    }

    fn pull_number(address: &PullRequestAddress) -> String {
        match address {
            PullRequestAddress::GitHub { number: n, .. } => number(*n),
            PullRequestAddress::GitLab { iid, .. } => number(*iid),
        }
    }

    /// `GITHUB_WATCH_COMMANDS.lineComments(address, page)`.
    pub fn github_line_comments(address: &PullRequestAddress, page: usize) -> Vec<String> {
        github_api(
            address,
            &format!("pulls/{}/comments", pull_number(address)),
            page,
        )
    }

    /// `GITHUB_WATCH_COMMANDS.conversationComments(address, page)`.
    pub fn github_conversation_comments(address: &PullRequestAddress, page: usize) -> Vec<String> {
        github_api(
            address,
            &format!("issues/{}/comments", pull_number(address)),
            page,
        )
    }

    /// `GITHUB_WATCH_COMMANDS.viewer(address)` and `GITLAB_WATCH_COMMANDS.viewer(address)`.
    pub fn viewer(address: &PullRequestAddress) -> Vec<String> {
        strings(&["api", "--hostname", address.host(), "user"])
    }

    /// `projects/<project>/merge_requests/<iid>`.
    pub(super) fn gitlab_merge_request_path(address: &PullRequestAddress) -> String {
        match address {
            PullRequestAddress::GitLab { project, iid, .. } => {
                format!(
                    "projects/{}/merge_requests/{}",
                    encode_uri_component(project),
                    number(*iid)
                )
            }
            PullRequestAddress::GitHub { .. } => String::new(),
        }
    }

    /// `GITLAB_WATCH_COMMANDS.mergeRequest(address)`.
    pub fn gitlab_merge_request(address: &PullRequestAddress) -> Vec<String> {
        strings(&[
            "api",
            "--hostname",
            address.host(),
            &gitlab_merge_request_path(address),
        ])
    }

    /// `pullRequest.number` or the merge request's `iid`, as the paths spell it.
    pub(super) fn spelled_number(address: &PullRequestAddress) -> String {
        pull_number(address)
    }
}

/// `REPLY_COMMANDS`.
pub mod reply_commands {
    use super::{PullRequestAddress, page_of, strings, watch_commands};

    /// `REPLY_COMMANDS.githubThreadReply(address, lineCommentId, body)`.
    pub fn github_thread_reply(
        address: &PullRequestAddress,
        line_comment_id: &str,
        body: &str,
    ) -> Vec<String> {
        let PullRequestAddress::GitHub {
            host, owner, repo, ..
        } = address
        else {
            return Vec::new();
        };
        let number = watch_commands::spelled_number(address);
        strings(&[
            "api",
            "--hostname",
            host,
            "--method",
            "POST",
            &format!("repos/{owner}/{repo}/pulls/{number}/comments/{line_comment_id}/replies"),
            "-f",
            &format!("body={body}"),
        ])
    }

    /// `REPLY_COMMANDS.githubConversation(address, body)`.
    pub fn github_conversation(address: &PullRequestAddress, body: &str) -> Vec<String> {
        let PullRequestAddress::GitHub {
            host, owner, repo, ..
        } = address
        else {
            return Vec::new();
        };
        let number = watch_commands::spelled_number(address);
        strings(&[
            "api",
            "--hostname",
            host,
            "--method",
            "POST",
            &format!("repos/{owner}/{repo}/issues/{number}/comments"),
            "-f",
            &format!("body={body}"),
        ])
    }

    /// `REPLY_COMMANDS.gitlabDiscussions(address, page)`.
    pub fn gitlab_discussions(address: &PullRequestAddress, page: usize) -> Vec<String> {
        let path = format!(
            "{}/discussions",
            watch_commands::gitlab_merge_request_path(address)
        );
        strings(&["api", "--hostname", address.host(), &page_of(&path, page)])
    }

    /// `REPLY_COMMANDS.gitlabDiscussionReply(address, discussionId, body)`.
    pub fn gitlab_discussion_reply(
        address: &PullRequestAddress,
        discussion_id: &str,
        body: &str,
    ) -> Vec<String> {
        let path = format!(
            "{}/discussions/{discussion_id}/notes",
            watch_commands::gitlab_merge_request_path(address)
        );
        strings(&[
            "api",
            "--hostname",
            address.host(),
            "--method",
            "POST",
            &path,
            "-f",
            &format!("body={body}"),
        ])
    }

    /// `REPLY_COMMANDS.gitlabNote(address, body)`.
    pub fn gitlab_note(address: &PullRequestAddress, body: &str) -> Vec<String> {
        let path = format!(
            "{}/notes",
            watch_commands::gitlab_merge_request_path(address)
        );
        strings(&[
            "api",
            "--hostname",
            address.host(),
            "--method",
            "POST",
            &path,
            "-f",
            &format!("body={body}"),
        ])
    }
}

// ── commentPlans.ts: what a reply reads of it ──────────────────────────

/// `answerOf(run)`.
pub(crate) fn answer_of(run: &Value) -> Option<&str> {
    let parsed = parsed_result_of(&run["result"]);
    parsed.as_object()?.get("result")?.as_str()
}

/// `parsedResultOf(result)`.
pub(crate) fn parsed_result_of(result: &Value) -> &Value {
    match result {
        Value::Object(fields) if fields.contains_key("parsed") => &fields["parsed"],
        other => other,
    }
}

/// `watchAnswers(runs)`.
pub(crate) fn watch_answers(runs: &[Value]) -> Vec<&Value> {
    runs.iter()
        .filter(|run| {
            run["action"] == WATCH_PULL_REQUEST_ACTION
                && run["status"] == "succeeded"
                && answer_of(run).is_some_and(|answer| answer != "waiting")
        })
        .collect()
}

pub(crate) fn id_of(value: &Value) -> &str {
    value["id"].as_str().unwrap_or_default()
}

/// `decisionOn(db, itemId, plan, before)`: the decision's move id, and whether it approved.
pub(crate) fn decision_on(
    store: &Store,
    item_id: &str,
    plan_run_id: &str,
    before: Option<&str>,
) -> Outcome<Option<(String, bool)>> {
    let transitions = store.read(|connection| {
        eo_core::core::repo::transitions::list_transitions_for_item(connection, item_id)
    })?;
    let decision = transitions.iter().rfind(|transition| {
        let id = id_of(transition);
        id > plan_run_id
            && before.is_none_or(|before| id < before)
            && transition["reason"]
                .as_str()
                .is_some_and(|reason| decided_label(reason).is_some())
    });
    let Some(decision) = decision else {
        return Ok(None);
    };
    let Some(from_step_id) = decision["fromStepId"].as_str() else {
        return Ok(None);
    };
    let label = decided_label(decision["reason"].as_str().unwrap_or_default()).unwrap_or_default();
    let step = store
        .read(|connection| eo_core::core::repo::pipelines::get_step(connection, from_step_id))?;
    let taken = step.as_ref().and_then(|step| {
        step["results"]
            .as_array()?
            .iter()
            .find(|result| result["label"].as_str() == Some(label))
            .cloned()
    });
    Ok(taken.map(|taken| (id_of(decision).to_owned(), taken["tone"] == "success")))
}

/// `/^decided "(.*)"(?: on the person's behalf)?$/`'s label.
fn decided_label(reason: &str) -> Option<&str> {
    let rest = reason.strip_prefix("decided \"")?;
    if rest.chars().any(is_line_terminator) {
        return None;
    }
    // `(.*)` is greedy: the longest label the rest allows.
    if let Some(label) = rest.strip_suffix("\" on the person's behalf") {
        return Some(label);
    }
    rest.strip_suffix('"')
}

/// A plan a person decided: its comment ids, and approved at a move, or rejected with a reason.
struct DecidedPlan {
    comment_ids: Vec<String>,
    approved: bool,
    decided_at: String,
    reason: Option<String>,
}

/// `decidedPlan(db, itemId, after, before)`.
fn decided_plan(
    store: &Store,
    item_id: &str,
    runs: &[Value],
    after: &str,
    before: Option<&str>,
) -> Outcome<Option<DecidedPlan>> {
    let run = runs.iter().rfind(|candidate| {
        let id = id_of(candidate);
        candidate["action"] == PLAN_COMMENT_RESPONSE_ACTION
            && candidate["status"] == "succeeded"
            && id > after
            && before.is_none_or(|before| id < before)
    });
    let Some(run) = run else {
        return Ok(None);
    };
    let Some(plan) =
        crate::wiring::outputs::plan_comment_response(parsed_result_of(&run["result"]))
    else {
        return Ok(None);
    };
    let comment_ids = plan["comments"]
        .as_array()
        .map(|comments| {
            comments
                .iter()
                .map(|entry| entry["comment_id"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default();
    let plan_id = id_of(run);
    let Some((decided_at, approved)) = decision_on(store, item_id, plan_id, before)? else {
        return Ok(None);
    };
    if approved {
        return Ok(Some(DecidedPlan {
            comment_ids,
            approved,
            decided_at,
            reason: None,
        }));
    }
    let comments = eo_core::core::store::comments::list_comments_for_item(store, item_id)?;
    let reason = comments
        .iter()
        .rfind(|comment| {
            let id = id_of(comment);
            comment["kind"] == "rejection"
                && comment["authorType"] != "engine"
                && id > plan_id
                && id < decided_at.as_str()
        })
        .and_then(|comment| comment["body"].as_str().map(str::to_owned));
    Ok(Some(DecidedPlan {
        comment_ids,
        approved,
        decided_at,
        reason,
    }))
}

// ── replyOnPullRequest.ts ──────────────────────────────────────────────

/// `ReplyText`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyText {
    Changed {
        reply: Option<String>,
        summary: String,
    },
    Rejected {
        reason: Option<String>,
    },
}

impl ReplyText {
    fn changed(&self) -> bool {
        matches!(self, Self::Changed { .. })
    }
}

/// `OwedReply`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwedReply {
    pub comment_id: String,
    pub answers: Vec<String>,
    pub text: ReplyText,
}

/// `ReplyProgress`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplyProgress {
    pub posted_comment_ids: Vec<String>,
    pub replied_to: Vec<String>,
    pub pending: Vec<String>,
}

impl ReplyProgress {
    pub fn to_value(&self) -> Value {
        json!({ "postedCommentIds": self.posted_comment_ids, "repliedTo": self.replied_to, "pending": self.pending })
    }
}

/// `stringsIn(value)`.
fn strings_in(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// `objectOf(run.result?.["raw"])?.[key]`.
fn raw_field<'a>(run: &'a Value, key: &str) -> &'a Value {
    match &run["result"]["raw"] {
        Value::Object(raw) => raw.get(key).unwrap_or(&Value::Null),
        _ => &Value::Null,
    }
}

fn reply_runs(runs: &[Value]) -> impl Iterator<Item = &Value> {
    runs.iter()
        .filter(|run| run["action"] == REPLY_ON_PULL_REQUEST_ACTION)
}

/// `alreadyReplied(runs)`.
fn already_replied(runs: &[Value]) -> Vec<String> {
    reply_runs(runs)
        .flat_map(|run| strings_in(raw_field(run, "repliedTo")))
        .collect()
}

fn unique(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for id in ids {
        if !seen.contains(&id) {
            seen.push(id);
        }
    }
    seen
}

/// `unsettledReplies(db, itemId)`.
pub fn unsettled_replies(runs: &[Value]) -> Vec<String> {
    let done = already_replied(runs);
    unique(reply_runs(runs).flat_map(|run| strings_in(raw_field(run, "pending"))))
        .into_iter()
        .filter(|id| !done.contains(id))
        .collect()
}

/// `Implemented`.
#[derive(Debug, Clone)]
struct Implemented {
    summary: String,
    replies: Vec<(String, String)>,
}

impl Implemented {
    fn reply_to(&self, id: &str) -> Option<&String> {
        self.replies
            .iter()
            .rev()
            .find(|(comment, _)| comment == id)
            .map(|(_, reply)| reply)
    }
}

/// `ImplementOutputSchema.safeParse(value)`'s `summary` and `replies`, by the zod the core reads.
fn implement_output(value: &Value) -> Option<Implemented> {
    let schema = crate::output_schemas::schemas()
        .iter()
        .find(|schema| schema.action == "implement")?;
    let parsed = eo_core::core::output_schemas::zod::parse(schema.zod.as_ref()?, value)
        .ok()?
        .ok()?;
    let replies = parsed["replies"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| {
                    (
                        entry["comment_id"].as_str().unwrap_or_default().to_owned(),
                        entry["reply"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Implemented {
        summary: parsed["summary"].as_str().unwrap_or_default().to_owned(),
        replies,
    })
}

/// `implementedIn(runs, after, before)`.
fn implemented_in(runs: &[Value], after: &str, before: Option<&str>) -> Option<Implemented> {
    for run in runs.iter().rev() {
        let id = id_of(run);
        if before.is_some_and(|before| id >= before) {
            continue;
        }
        if id <= after {
            break;
        }
        if run["action"] != "implement" || run["status"] != "succeeded" {
            continue;
        }
        if let Some(implemented) = implement_output(parsed_result_of(&run["result"])) {
            return Some(implemented);
        }
    }
    None
}

/// What `textOf` holds for one id: `changed(implemented)(id)` or a rejection.
#[derive(Clone)]
enum Owed {
    Changed(Implemented, String),
    Rejected(Option<String>),
}

impl Owed {
    fn text(&self, twin: Option<&str>) -> ReplyText {
        match self {
            Self::Changed(implemented, id) => ReplyText::Changed {
                reply: implemented
                    .reply_to(id)
                    .or_else(|| twin.and_then(|twin| implemented.reply_to(twin)))
                    .cloned(),
                summary: implemented.summary.clone(),
            },
            Self::Rejected(reason) => ReplyText::Rejected {
                reason: reason.clone(),
            },
        }
    }
}

/// `repliesOwed(db, itemId)`.
pub fn replies_owed(store: &Store, item_id: &str, runs: &[Value]) -> Outcome<Vec<OwedReply>> {
    let rounds = watch_answers(runs);
    let mut text_of: Vec<(String, Owed)> = Vec::new();
    let mut set = |id: String, owed: Owed| match text_of.iter_mut().find(|(held, _)| *held == id) {
        Some((_, kept)) => *kept = owed,
        None => text_of.push((id, owed)),
    };
    for (index, round) in rounds.iter().enumerate() {
        let before = rounds.get(index + 1).map(|next| id_of(next));
        let round_id = id_of(round);
        match answer_of(round) {
            Some("author_commented") => {
                let Some(implemented) = implemented_in(runs, round_id, before) else {
                    continue;
                };
                for id in strings_in(raw_field(round, "handled")) {
                    set(id.clone(), Owed::Changed(implemented.clone(), id));
                }
            }
            Some("others_commented" | "changes_requested") => {
                let Some(decided) = decided_plan(store, item_id, runs, round_id, before)? else {
                    continue;
                };
                if decided.approved {
                    let Some(implemented) = implemented_in(runs, &decided.decided_at, before)
                    else {
                        continue;
                    };
                    for id in decided.comment_ids {
                        set(id.clone(), Owed::Changed(implemented.clone(), id));
                    }
                } else {
                    for id in decided.comment_ids {
                        set(id, Owed::Rejected(decided.reason.clone()));
                    }
                }
            }
            _ => {}
        }
    }

    let done = already_replied(runs);
    let waiting: Vec<&(String, Owed)> = text_of
        .iter()
        .filter(|(id, _)| !done.contains(id))
        .collect();
    let is_waiting = |id: &str| waiting.iter().any(|(held, _)| held == id);
    let mut owed = Vec::new();
    for (id, text) in &waiting {
        let review = id
            .strip_prefix("changes-requested:")
            .map(forge_comment_id::review);
        if review.as_deref().is_some_and(is_waiting) {
            continue;
        }
        let twin = id.strip_prefix("review:").map(changes_requested_news_id);
        let answers = match twin {
            Some(twin) if is_waiting(&twin) => vec![id.clone(), twin],
            _ => vec![id.clone()],
        };
        owed.push(OwedReply {
            comment_id: id.clone(),
            text: text.text(answers.get(1).map(String::as_str)),
            answers,
        });
    }
    Ok(owed)
}

/// `replyBody(text, headSha)`.
pub fn reply_body(text: &ReplyText, head_sha: &str) -> String {
    match text {
        ReplyText::Rejected { reason } => reason.clone().unwrap_or_else(|| {
            "The person EO works for decided not to act on this comment, and gave no reason."
                .to_owned()
        }),
        ReplyText::Changed {
            reply: Some(reply), ..
        } => format!("{reply}\n\nPushed in {head_sha}."),
        ReplyText::Changed {
            reply: None,
            summary,
        } => format!("Addressed in {head_sha}: {summary}"),
    }
}

/// `ReplyTarget`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyTarget {
    Thread(String),
    Discussion(String),
    Conversation(Option<String>),
}

/// `pageUrl(url)`.
fn page_url(url: &str) -> String {
    let trimmed = eo_core::ported::js_trim(url);
    let end = trimmed.find(['?', '#']).unwrap_or(trimmed.len());
    trimmed[..end].to_owned()
}

/// `replyTarget(address, url, commentId)`.
pub fn reply_target(address: &PullRequestAddress, url: &str, comment_id: &str) -> ReplyTarget {
    let (kind, id) = comment_id.split_once(':').unwrap_or((comment_id, ""));
    let page = page_url(url);
    let digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    if matches!(address, PullRequestAddress::GitHub { .. }) {
        return match kind {
            "review-comment" => ReplyTarget::Thread(id.to_owned()),
            "issue-comment" => ReplyTarget::Conversation(Some(format!("{page}#issuecomment-{id}"))),
            "review" => ReplyTarget::Conversation(Some(format!("{page}#pullrequestreview-{id}"))),
            "changes-requested" if digits(id) => {
                ReplyTarget::Conversation(Some(format!("{page}#pullrequestreview-{id}")))
            }
            _ => ReplyTarget::Conversation(None),
        };
    }
    if kind == "note" {
        return ReplyTarget::Discussion(id.to_owned());
    }
    let note = (kind == "changes-requested")
        .then(|| id.strip_prefix("note-").filter(|note| digits(note)))
        .flatten();
    ReplyTarget::Conversation(note.map(|note| format!("{page}#note_{note}")))
}

/// `conversationBody(link, body)`.
fn conversation_body(link: Option<&str>, body: &str) -> String {
    match link {
        None => format!("In reply to the request for changes:\n\n{body}"),
        Some(link) => format!("In reply to {link}:\n\n{body}"),
    }
}

/// `marked(body, answers)`.
fn marked(body: &str, answers: &[String]) -> String {
    format!("{body}\n\n{}", reply_mark(answers))
}

/// `PostRepliesInput`.
pub struct PostRepliesInput<'a> {
    pub address: &'a PullRequestAddress,
    pub url: &'a str,
    pub owed: &'a [OwedReply],
    pub unsettled: &'a [String],
    pub own_comments: &'a [String],
    pub cwd: &'a str,
    pub signal: Option<&'a AbortSignal>,
    pub report: &'a dyn Fn(&str),
    pub record: &'a dyn Fn(&ReplyProgress) -> Result<(), String>,
}

/// `PostRepliesOutcome`.
pub enum PostRepliesOutcome {
    Posted {
        progress: ReplyProgress,
        found: usize,
    },
    Refused {
        refused: String,
        progress: ReplyProgress,
    },
}

/// `JSON.parse(text)`, or none.
fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// `idIn(value)`.
fn id_in(value: &Value) -> String {
    match value.as_object().and_then(|fields| fields.get("id")) {
        Some(Value::String(id)) => id.clone(),
        Some(Value::Number(id)) => eo_js::number_to_string(id.as_f64().unwrap_or(f64::NAN)),
        _ => String::new(),
    }
}

/// `textIn(value, field)`.
fn text_in(value: &Value, field: &str) -> String {
    value
        .as_object()
        .and_then(|fields| fields.get(field))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// `said(cli, result)`.
fn said(cli: &str, result: &CliResult) -> String {
    if result.not_found {
        return format!("`{cli}` is not installed, or is not on EO's PATH.");
    }
    let error = eo_core::ported::js_trim(&result.error);
    let stdout = eo_core::ported::js_trim(&result.stdout);
    let told = if !error.is_empty() {
        error
    } else if !stdout.is_empty() {
        stdout
    } else {
        "nothing"
    };
    format!("`{cli}` said: {told}")
}

/// `ForgeComment`.
struct ForgeComment {
    id: String,
    author: String,
    body: String,
}

/// `postReplies(input)`.
pub async fn post_replies(input: &PostRepliesInput<'_>) -> Result<PostRepliesOutcome, String> {
    let address = input.address;
    let url = input.url;
    let github = matches!(address, PullRequestAddress::GitHub { .. });
    let cli = cli_for(address.forge());
    let mut progress = ReplyProgress::default();
    let call =
        |args: Vec<String>| async move { run_cli(cli, &args, input.cwd, input.signal).await };
    let refuse = |refused: String, progress: ReplyProgress| {
        Ok(PostRepliesOutcome::Refused { refused, progress })
    };
    let reconciling = !input.unsettled.is_empty();

    let mut head_sha: Option<String> = None;
    if input.owed.iter().any(|reply| reply.text.changed()) {
        let viewed = call(if github {
            watch_commands::github_view(url)
        } else {
            watch_commands::gitlab_merge_request(address)
        })
        .await;
        if !viewed.ok {
            return refuse(
                format!(
                    "EO could not read the head commit of {url}, which the replies name. {}",
                    said(cli, &viewed)
                ),
                progress,
            );
        }
        let value = parse_json(&viewed.stdout).unwrap_or(Value::Null);
        let sha = value
            .as_object()
            .and_then(|fields| fields.get(if github { "headRefOid" } else { "sha" }));
        match sha.and_then(Value::as_str).filter(|sha| !sha.is_empty()) {
            Some(sha) => head_sha = Some(sha.to_owned()),
            None => {
                return refuse(
                    format!(
                        "The forge did not say what the head commit of {url} is, which the replies name."
                    ),
                    progress,
                );
            }
        }
    }

    // `listAll(argsFor, what)`.
    let list_all = |args_for: &dyn Fn(usize) -> Vec<String>, what: &'static str| {
        let pages: Vec<Vec<String>> = (1..=MAX_PAGES).map(args_for).collect();
        async move {
            let mut entries = Vec::new();
            for args in pages {
                let listed = call(args).await;
                if !listed.ok {
                    return Err(format!(
                        "EO could not list the {what} on {url}. {}",
                        said(cli, &listed)
                    ));
                }
                let Some(Value::Array(value)) = parse_json(&listed.stdout) else {
                    return Err(format!("`{cli}` did not list the {what} on {url}."));
                };
                let short = value.len() < PAGE_SIZE;
                entries.extend(value);
                if short {
                    return Ok(entries);
                }
            }
            Err(format!(
                "{url} has more than {} {what}, so EO stopped rather than reply on part of the list.",
                MAX_PAGES * PAGE_SIZE
            ))
        }
    };

    let targets: Vec<ReplyTarget> = input
        .owed
        .iter()
        .map(|reply| reply_target(address, url, &reply.comment_id))
        .collect();
    let mut comments: Vec<ForgeComment> = Vec::new();
    let mut thread_of: Vec<(String, String)> = Vec::new();
    let set_thread = |id: String, thread: String, held: &mut Vec<(String, String)>| match held
        .iter_mut()
        .find(|(key, _)| *key == id)
    {
        Some((_, kept)) => *kept = thread,
        None => held.push((id, thread)),
    };

    if github {
        if reconciling
            || targets
                .iter()
                .any(|target| matches!(target, ReplyTarget::Thread(_)))
        {
            let lines = match list_all(
                &|page| watch_commands::github_line_comments(address, page),
                "line comments",
            )
            .await
            {
                Ok(lines) => lines,
                Err(refused) => return refuse(refused, progress),
            };
            for line in &lines {
                let id = id_in(line);
                if id.is_empty() {
                    continue;
                }
                let root = match line
                    .as_object()
                    .and_then(|fields| fields.get("in_reply_to_id"))
                {
                    Some(Value::Number(root)) => {
                        eo_js::number_to_string(root.as_f64().unwrap_or(f64::NAN))
                    }
                    Some(Value::String(root)) => root.clone(),
                    _ => id.clone(),
                };
                set_thread(id.clone(), root, &mut thread_of);
                comments.push(ForgeComment {
                    id: forge_comment_id::line_comment(&id),
                    author: text_in(&line["user"], "login"),
                    body: text_in(line, "body"),
                });
            }
        }
        if reconciling {
            let conversation = match list_all(
                &|page| watch_commands::github_conversation_comments(address, page),
                "conversation comments",
            )
            .await
            {
                Ok(conversation) => conversation,
                Err(refused) => return refuse(refused, progress),
            };
            for entry in &conversation {
                let id = id_in(entry);
                if !id.is_empty() {
                    comments.push(ForgeComment {
                        id: forge_comment_id::conversation_comment(&id),
                        author: text_in(&entry["user"], "login"),
                        body: text_in(entry, "body"),
                    });
                }
            }
        }
    } else if reconciling
        || targets
            .iter()
            .any(|target| matches!(target, ReplyTarget::Discussion(_)))
    {
        let discussions = match list_all(
            &|page| reply_commands::gitlab_discussions(address, page),
            "discussions",
        )
        .await
        {
            Ok(discussions) => discussions,
            Err(refused) => return refuse(refused, progress),
        };
        for discussion in &discussions {
            let (Some(Value::String(id)), Some(Value::Array(notes))) = (
                discussion.as_object().and_then(|fields| fields.get("id")),
                discussion
                    .as_object()
                    .and_then(|fields| fields.get("notes")),
            ) else {
                continue;
            };
            for note in notes {
                let note_id = id_in(note);
                if note_id.is_empty() {
                    continue;
                }
                set_thread(note_id.clone(), id.clone(), &mut thread_of);
                comments.push(ForgeComment {
                    id: forge_comment_id::note(&note_id),
                    author: text_in(&note["author"], "username"),
                    body: text_in(note, "body"),
                });
            }
        }
    }
    let thread = |id: &str| {
        thread_of
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, thread)| thread.clone())
    };

    let mut found = 0usize;
    if reconciling {
        let viewed = call(watch_commands::viewer(address)).await;
        let viewer = if viewed.ok {
            text_in(
                &parse_json(&viewed.stdout).unwrap_or(Value::Null),
                if github { "login" } else { "username" },
            )
        } else {
            String::new()
        };
        if viewer.is_empty() {
            let told = format!(
                "EO could not read which account `{cli}` is signed in as, so it could not tell whether the reply it was posting when it last stopped is on {url}. {}",
                if viewed.ok {
                    String::new()
                } else {
                    said(cli, &viewed)
                }
            );
            return refuse(eo_core::ported::js_trim(&told).to_owned(), progress);
        }
        for comment in &comments {
            let Some(answers) = marked_reply_to(&comment.body) else {
                continue;
            };
            if input.own_comments.contains(&comment.id)
                || comment.author.to_lowercase() != viewer.to_lowercase()
            {
                continue;
            }
            progress.posted_comment_ids.push(comment.id.clone());
            progress.replied_to.extend(answers);
            found += 1;
        }
        if found > 0 {
            (input.report)(&format!(
                "Found {found} repl{} EO posted before without recording {}.",
                if found == 1 { "y" } else { "ies" },
                if found == 1 { "it" } else { "them" }
            ));
            (input.record)(&progress)?;
        }
    }

    for reply in input.owed {
        let answers: Vec<String> = reply
            .answers
            .iter()
            .filter(|id| !progress.replied_to.contains(id))
            .cloned()
            .collect();
        if answers.is_empty() {
            continue;
        }
        let body = marked(
            &reply_body(&reply.text, head_sha.as_deref().unwrap_or_default()),
            &answers,
        );
        let target = reply_target(address, url, &reply.comment_id);
        let (args, spell): (Vec<String>, fn(&str) -> String) = if github {
            let root = match &target {
                ReplyTarget::Thread(line) => thread(line),
                _ => None,
            };
            match root {
                Some(root) => (
                    reply_commands::github_thread_reply(address, &root, &body),
                    forge_comment_id::line_comment,
                ),
                None => {
                    let link = match &target {
                        ReplyTarget::Thread(line) => {
                            Some(format!("{}#discussion_r{line}", page_url(url)))
                        }
                        ReplyTarget::Conversation(link) => link.clone(),
                        ReplyTarget::Discussion(_) => None,
                    };
                    (
                        reply_commands::github_conversation(
                            address,
                            &conversation_body(link.as_deref(), &body),
                        ),
                        forge_comment_id::conversation_comment,
                    )
                }
            }
        } else {
            let discussion = match &target {
                ReplyTarget::Discussion(note) => thread(note),
                _ => None,
            };
            let link = match &target {
                ReplyTarget::Discussion(note) => Some(format!("{}#note_{note}", page_url(url))),
                ReplyTarget::Conversation(link) => link.clone(),
                ReplyTarget::Thread(_) => None,
            };
            let args = match discussion {
                Some(discussion) => {
                    reply_commands::gitlab_discussion_reply(address, &discussion, &body)
                }
                None => {
                    reply_commands::gitlab_note(address, &conversation_body(link.as_deref(), &body))
                }
            };
            (args, forge_comment_id::note)
        };
        (input.report)(&format!("Replying to {}.", reply.comment_id));
        progress.pending = answers.clone();
        (input.record)(&progress)?;
        let result = call(args).await;
        if !result.ok {
            return refuse(
                format!(
                    "The forge refused the reply to {} on {url}. {}",
                    reply.comment_id,
                    said(cli, &result)
                ),
                progress,
            );
        }
        let id = id_in(&parse_json(&result.stdout).unwrap_or(Value::Null));
        if id.is_empty() {
            return refuse(
                format!(
                    "The reply to {} was posted on {url}, but the forge did not say its id. The watch knows it for EO's by the mark it carries, and the next reply finds it the same way rather than post it again.",
                    reply.comment_id
                ),
                progress,
            );
        }
        progress.posted_comment_ids.push(spell(&id));
        progress.replied_to.extend(answers);
        progress.pending = Vec::new();
        (input.record)(&progress)?;
    }
    Ok(PostRepliesOutcome::Posted { progress, found })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_read_as_the_typescript_reads_them() {
        assert_eq!(
            parse_pull_request_url(" https://GitHub.com/acme/api/pull/7#x ", None),
            Some(PullRequestAddress::GitHub {
                host: "github.com".into(),
                owner: "acme".into(),
                repo: "api".into(),
                number: 7.0
            })
        );
        assert_eq!(
            parse_pull_request_url(
                "https://gitlab.example.com/group/sub/api/-/merge_requests/12",
                None
            ),
            Some(PullRequestAddress::GitLab {
                host: "gitlab.example.com".into(),
                project: "group/sub/api".into(),
                iid: 12.0
            })
        );
        assert_eq!(
            parse_pull_request_url("https://github.com/acme/api/pull/7", Some("gitlab")),
            None
        );
        assert_eq!(
            parse_pull_request_url("https://github.com/acme/api/pull/7x", None),
            None
        );
    }

    #[test]
    fn a_mark_reads_back() {
        let body = format!(
            "done\n\n{}",
            reply_mark(&["review:1".into(), "changes-requested:1".into()])
        );
        assert_eq!(
            marked_reply_to(&body),
            Some(vec!["review:1".into(), "changes-requested:1".into()])
        );
        assert_eq!(
            marked_reply_to("<!-- eo-reply-to: a > b --> <!-- eo-reply-to: c -->"),
            Some(vec!["c".into()])
        );
        assert_eq!(marked_reply_to("nothing"), None);
        assert_eq!(
            decided_label("decided \"Approve\" on the person's behalf"),
            Some("Approve")
        );
        assert_eq!(decided_label("decided \"Approve\""), Some("Approve"));
    }

    #[test]
    fn targets_are_the_typescripts() {
        let github =
            parse_pull_request_url("https://github.com/a/b/pull/3", None).expect("an address");
        assert_eq!(
            reply_target(
                &github,
                "https://github.com/a/b/pull/3?x",
                "changes-requested:55"
            ),
            ReplyTarget::Conversation(Some(
                "https://github.com/a/b/pull/3#pullrequestreview-55".into()
            ))
        );
        let gitlab = parse_pull_request_url("https://g.example/a/b/-/merge_requests/3", None)
            .expect("an address");
        assert_eq!(
            reply_target(
                &gitlab,
                "https://g.example/a/b/-/merge_requests/3",
                "changes-requested:note-9"
            ),
            ReplyTarget::Conversation(Some(
                "https://g.example/a/b/-/merge_requests/3#note_9".into()
            ))
        );
        assert_eq!(
            reply_commands::gitlab_note(&gitlab, "x")[5],
            "projects/a%2Fb/merge_requests/3/notes"
        );
    }
}
