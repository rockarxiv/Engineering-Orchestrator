//! The developer pack's parts of a turn's prompt (rust/W8.md P5, on R2's trait methods): its
//! section renderers' texts (`sections.ts`, `forge/commentPlans.ts`' three, and
//! `notCheckedSection.ts`), the framing it adds to the task line (`reviewAppendix ??
//! implementAppendix`), and where a stacked dependency stands (`stackedDependencyNotes`).
//!
//! What is answered here, and what is still Node's, decided per call:
//!
//! - `context.sections`: here, the comment-plan renderers included since P2b
//!   (`forge::comment_plans`), which read the pull request's comments as the forge's watch
//!   recorded them.
//! - `context.taskAppendix`: here, `implementAppendix` included (the work's name is P1a's
//!   `workspace::work_name`, over the item's and its parent's rows); a `review`'s framing
//!   (`reviewAppendix`, which reads the repository's template through git) is P2b's
//!   `forge::review_appendix`, asked before this.
//! - `context.dependencyNotes`: here, a stacked item's note naming the dependency's branch
//!   through P1a's `itemBranchName` (rust/W8.md LE-2).

use eo_core::core::repo::items::get_item_by_key;
use eo_core::core::unported::Deps;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::answering::{Native, js_string, read, require_item, runs_of, set, text};
use crate::scheduling::GIT_WORKTREE_KIND;
use crate::workspace::state::jira_state_of;
use crate::workspace::work_name::{WorkNameKind, work_name_of};
use eo_core::core::supervisor::registry_answers::pack_meaning_in_force;

/// `MAX_OUTPUT_SECTION_CHARS` (EO-298).
const MAX_OUTPUT_SECTION_CHARS: usize = 12_000;

/// `eoToolName(name)`: `EO_TOOL_PREFIX` and the name, as the prompt names EO's own tools.
fn eo_tool_name(name: &str) -> String {
    format!("mcp__eo__{name}")
}

/// `TICKET_FILES_DIRECTORY` (`workspace/ticketFiles.ts`).
const TICKET_FILES_DIRECTORY: &str = ".eo-attachments";

/// JavaScript's `\s` at the start of a line.
fn js_space(character: char) -> bool {
    character.is_whitespace() || character == '\u{feff}'
}

/// `closeCutFence(text)`: a fence the cut left open, closed.
fn close_cut_fence(text: &str) -> String {
    let mut open: Option<String> = None;
    for line in text.split('\n') {
        let rest = line.trim_start_matches(js_space);
        let Some(first) = rest
            .chars()
            .next()
            .filter(|first| *first == '`' || *first == '~')
        else {
            continue;
        };
        let marker: String = rest.chars().take_while(|next| *next == first).collect();
        if marker.chars().count() < 3 {
            continue;
        }
        open = match open {
            None => Some(marker),
            Some(opened)
                if opened.starts_with(first)
                    && marker.chars().count() >= opened.chars().count() =>
            {
                None
            }
            still => still,
        };
    }
    match open {
        None => text.to_owned(),
        Some(marker) => format!("{text}\n{marker}"),
    }
}

/// `text.slice(0, units)`, in UTF-16 units as JavaScript counts a string.
fn utf16_prefix(text: &str, units: usize) -> String {
    let prefix: Vec<u16> = text.encode_utf16().take(units).collect();
    String::from_utf16_lossy(&prefix)
}

/// The `currentOutput` renderer (EO-298): what the item has produced so far, a diff inlined up to
/// a point.
fn current_output(output: &Value) -> Option<String> {
    if output.is_null() {
        return None;
    }
    let body = output["body"].as_str().unwrap_or_default();
    let length = body.encode_utf16().count();
    let body = if length <= MAX_OUTPUT_SECTION_CHARS {
        body.to_owned()
    } else {
        format!(
            "{}\n\n[{} more characters — read the whole of it with `{}` on {}]",
            close_cut_fence(&utf16_prefix(body, MAX_OUTPUT_SECTION_CHARS)),
            length - MAX_OUTPUT_SECTION_CHARS,
            eo_tool_name("comment_read"),
            js_string(&output["id"])
        )
    };
    let mut lines = vec![
        "## The current output".to_owned(),
        String::new(),
        if output.get("parentId") == Some(&Value::Null) {
            "What this ticket has produced so far. Work from this rather than from anything further up the thread."
        } else {
            "What this ticket has produced so far, as it stands now. It supersedes an earlier version — somebody may have corrected it, so work from this and not from what is further up the thread."
        }
        .to_owned(),
        String::new(),
        body,
    ];
    let attachments = output["attachments"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !attachments.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "Files it carries (metadata only; use `{}` for content):",
            eo_tool_name("attachment_read")
        ));
        lines.extend(attachments.iter().map(|attachment| {
            format!(
                "- ID: {}; name: {}; MIME type: {}; size: {} bytes",
                js_string(&attachment["id"]),
                js_string(&attachment["name"]),
                js_string(&attachment["mimeType"]),
                js_string(&attachment["size"])
            )
        }));
    }
    Some(lines.join("\n"))
}

/// `item.actionOverrides.get(action)`: the overrides arrive as a `Map`'s entries, the last of a
/// key winning as `new Map(entries)` keeps it.
fn override_of<'a>(item: &'a Value, action: &str) -> Option<&'a Value> {
    item["actionOverrides"]
        .as_array()?
        .iter()
        .rev()
        .find(|entry| entry[0].as_str() == Some(action))
        .map(|entry| &entry[1])
}

/// The `clarify` renderer (KAN-19): what `refine` means when the work arrived already written.
fn clarify(input: &Value, action: &str, pack_action: bool) -> Option<String> {
    let schema = override_of(&input["item"], action).and_then(|override_| override_.get("schema"));
    if !pack_action || action != "refine" || schema.and_then(Value::as_str) != Some("clarify") {
        return None;
    }
    Some([
        "## This is already written — do not decompose it",
        "",
        "This ticket was not produced by decomposing a feature. A person wrote it, and it is being brought in as it stands. Ignore the `refine` section of your instructions: you are not producing stories, and producing them would replace their work with your own.",
        "",
        "Your only job is to decide whether it can be implemented as written. Read it and the whole thread, and read the code where the answer is in the code — a question the codebase can answer is not a question for a person.",
        "",
        "If something genuinely cannot be settled without them — a scope boundary, a decision between readings that changes the design, an acceptance criterion that cannot be checked — return `{ \"outcome\": { \"status\": \"clarification_required\", \"questions\": [...] } }` rather than writing a comment. Your run ends there and the ticket waits until every question you asked has an answer, so ask all of them at once.",
        "",
        "If it can be implemented as written, return your result. Do not ask a question you could answer yourself, and do not ask one to be safe: every question here stops the work and waits for a human.",
    ]
    .join("\n"))
}

/// The `acceptanceCriteria` renderer (EO-213, EO-200).
fn acceptance_criteria(item: &Value) -> Option<String> {
    let criteria = item["acceptanceCriteria"].as_array()?;
    if criteria.is_empty() {
        return None;
    }
    let mut lines = vec!["## Acceptance Criteria".to_owned()];
    lines.extend(
        criteria
            .iter()
            .map(|criterion| format!("- {}", js_string(criterion))),
    );
    Some(lines.join("\n"))
}

/// The `ticketFiles` renderer (EO-413): where a file for the ticket and not the branch goes.
fn ticket_files(item: &Value) -> Option<String> {
    if item["workspaceKind"].as_str() != Some(GIT_WORKTREE_KIND) {
        return None;
    }
    Some(
        [
            "## Files for the ticket, not the branch".to_owned(),
            String::new(),
            format!(
                "A file you make only to put on this ticket — a screenshot, a captured log, a test report — goes in `{TICKET_FILES_DIRECTORY}/` at the top of your checkout, and is attached with `{}`. Git does not see that directory: nothing in it is staged by `git add -A`, committed, or counted as uncommitted work. A file that belongs to the change itself goes where it belongs in the repository, as always.",
                eo_tool_name("attachment_add")
            ),
        ]
        .join("\n"),
    )
}

/// The `sandbox` renderer (EO-934).
fn sandbox(item: &Value) -> String {
    let writable = if item["workspaceKind"].as_str() == Some(GIT_WORKTREE_KIND) {
        "your checkout, the git directories a commit needs, and the paths the repository lists as extra writable paths"
    } else {
        "the directory you work in"
    };
    [
        "## Sandbox".to_owned(),
        String::new(),
        format!(
            "You run sandboxed on this turn. Your shell commands may write only {writable}; a write anywhere else fails with a read-only file system. You hold no forge credentials and you never push: EO pushes your work itself. A command the sandbox blocks fails rather than asking anyone — work around it, or say in your result what it stopped."
        ),
    ]
    .join("\n")
}

/// `isSkippedStep(step)` (`workspace/verify.ts`).
fn is_skipped_step(step: &Value) -> bool {
    let Some(fields) = step.as_object() else {
        return false;
    };
    let name = fields.get("name");
    if fields.get("skipped") == Some(&Value::Bool(true)) {
        return name.is_some_and(Value::is_string);
    }
    let Some(name) = name.and_then(Value::as_str) else {
        return false;
    };
    fields.get("ok") == Some(&Value::Bool(true))
        && matches!(name, "test" | "lint" | "build")
        && fields.get("detail").and_then(Value::as_str)
            == Some(format!("No {name} command configured — skipped.").as_str())
}

/// `notCheckedSteps(verification)`: the checks a verification skipped for want of a command.
fn not_checked_steps(verification: &Value) -> Vec<String> {
    verification["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|step| is_skipped_step(step))
        .filter_map(|step| step["name"].as_str().map(str::to_owned))
        .collect()
}

/// `listed(names)`: "a", "a or b", "a, b or c".
fn listed(names: &[&String]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).clone(),
        [rest @ .., last] => format!(
            "{} or {last}",
            rest.iter()
                .map(|name| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// The `notChecked` renderer (EO-927): what a reviewer is told when the verification it stands on
/// checked less than its instructions say.
fn not_checked(
    connection: &Connection,
    input: &Value,
    action: &str,
    pack_action: bool,
) -> Result<Option<String>, String> {
    if !pack_action || action != "review" {
        return Ok(None);
    }
    let key = js_string(&input["item"]["key"]);
    let Some(item) = get_item_by_key(connection, &key).map_err(|error| error.to_string())? else {
        return Ok(None);
    };
    let verified = runs_of(connection, text(&item, "id").unwrap_or_default())?
        .into_iter()
        .rev()
        .find(|run| {
            text(run, "action") == Some("implement")
                && text(run, "status") == Some("succeeded")
                && set(run, "verification")
        });
    let not_checked = not_checked_steps(
        verified
            .as_ref()
            .map_or(&Value::Null, |run| &run["verification"]),
    );
    if not_checked.is_empty() {
        return Ok(None);
    }
    let others: Vec<&String> = not_checked.iter().filter(|name| *name != "test").collect();
    let one = others.len() == 1;
    if others.len() == not_checked.len() {
        return Ok(Some(
            [
                "## Checks EO did not run".to_owned(),
                String::new(),
                format!(
                    "This repository has no {} command configured, so EO's verification of this branch did not check {}. The checks your instructions say passed do not include {}.",
                    listed(&others),
                    if one { "it" } else { "them" },
                    if one { "that one" } else { "those" }
                ),
            ]
            .join("\n"),
        ));
    }
    let mut lines = vec![
        "## No tests were run".to_owned(),
        String::new(),
        "EO verified this branch without running any tests: this repository has no test command configured. Where your instructions say the configured checks pass, that covers no tests here, so nothing EO ran has shown that this change works.".to_owned(),
    ];
    if !others.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "There is no {} command configured either, so {} not checked.",
            listed(&others),
            if one { "that was" } else { "those were" }
        ));
    }
    lines.push(String::new());
    lines.push("If you run any of the repository's tests yourself in the worktree, say in your verdict which, and what they showed.".to_owned());
    Ok(Some(lines.join("\n")))
}

/// One renderer's answer, as `context.sections` lists it.
fn section(id: &str, after: &str, volatile: bool, text: Option<String>) -> Value {
    json!({ "id": id, "after": after, "volatile": volatile, "text": text })
}

/// `context.sections({ input })`: each of the pack's renderers, in the order the pack installs
/// them, with its text for this turn's render input. The comment-plan renderers' texts are read
/// off the forge watch's records first (`forge::comment_plans`, P2b).
pub fn section_texts(deps: Deps<'_>, args: &Value) -> Native {
    let input = args.get("input").unwrap_or(&Value::Null);
    let action = js_string(&input["action"]);
    let pack_action = input["packAction"] == Value::Bool(true);
    let [plan_comment_response, review_plan, approved_plan] =
        match crate::forge::comment_plans::texts(deps.store, input, &action, pack_action) {
            Ok(texts) => texts,
            Err(thrown) => return Some(Err(thrown.0)),
        };
    let answer = read(deps.store, |connection| {
        let item = &input["item"];
        let plan_mode = input["planMode"] == Value::Bool(true);
        let sandboxed = input["sandboxed"] == Value::Bool(true);
        Ok(Some(json!([
            section("clarify", "task", false, clarify(input, &action, pack_action)),
            section(
                "planModeCheck",
                "planMode",
                false,
                (plan_mode && pack_action && action == "implement").then(|| "The worktree is checked after this run: leaving changes in it is a failure of this instruction, not a head start.".to_owned()),
            ),
            section("currentOutput", "item", true, current_output(&input["currentOutput"])),
            section("acceptanceCriteria", "item", false, acceptance_criteria(item)),
            section("ticketFiles", "item", false, ticket_files(item)),
            section("sandbox", "item", true, sandboxed.then(|| sandbox(item))),
            section("planCommentResponse", "task", true, plan_comment_response),
            section("reviewPlan", "task", true, review_plan),
            section("approvedPlan", "task", true, approved_plan),
            section(
                "notChecked",
                "task",
                true,
                not_checked(connection, input, &action, pack_action)?
            ),
        ])))
    });
    answer.transpose()
}

/// `commitNamingFor(db, item)` (EO-768), given the item's parent as read: the Reference that
/// names the work, and every key no commit may name, in the TypeScript's order; none where no
/// Reference names it.
pub(crate) fn commit_naming(item: &Value, parent: Option<&Value>) -> Option<(String, Vec<String>)> {
    let name = work_name_of(item, parent);
    if name.kind != WorkNameKind::Reference {
        return None;
    }
    let reference = name.value.to_lowercase();
    let candidates = [
        text(item, "key").map(str::to_owned),
        parent
            .and_then(|parent| text(parent, "key"))
            .map(str::to_owned),
        jira_state_of(item).0,
        parent.and_then(|parent| jira_state_of(parent).0),
    ];
    let mut keys: Vec<String> = Vec::new();
    for key in candidates.into_iter().flatten() {
        if key.to_lowercase() != reference && !keys.contains(&key) {
            keys.push(key);
        }
    }
    Some((name.value, keys))
}

/// `implementAppendix`'s text once `packMeaningInForce` holds: the commit-message instruction
/// where a Reference names the work.
fn implement_appendix(item: &Value, parent: Option<&Value>) -> Option<String> {
    let (reference, keys) = commit_naming(item, parent)?;
    Some(format!(
        "## Commit messages\n\nThis work is filed under {reference}: refer to it by that name in commit messages. \
         Do not put {} or any other Jira key in any commit message, subject or body, even where the repository's history does. \
         EO checks the commits this branch adds and sends the work back if one of them names such a key.",
        keys.join(", ")
    ))
}

/// `context.taskAppendix({ itemId, action, role })`: `reviewAppendix ?? implementAppendix`, with
/// `implementAppendix` answered here (the work's name is the item's and its parent's rows); None
/// for a `review` on a repository that opens pull requests, whose framing reads the repository's
/// template through git (P2b), and wherever the core cannot vouch for `packMeaningInForce`.
pub fn task_appendix(deps: Deps<'_>, args: &Value) -> Native {
    let action = js_string(args.get("action").unwrap_or(&Value::Null));
    let answer = read(deps.store, |connection| {
        let item = require_item(connection, args.get("itemId").unwrap_or(&Value::Null))?;
        match action.as_str() {
            "implement" => {
                let role = args.get("role").and_then(Value::as_str);
                let id = text(&item, "id").unwrap_or_default();
                let Some(meaning) = pack_meaning_in_force(connection, id, role, &action)? else {
                    return Ok(None);
                };
                if !meaning {
                    return Ok(Some(Value::Null));
                }
                let parent = match text(&item, "parentId") {
                    Some(parent) => eo_core::core::store::items::get_item(connection, parent)
                        .map_err(|error| error.to_string())?,
                    None => None,
                };
                Ok(Some(
                    implement_appendix(&item, parent.as_ref()).map_or(Value::Null, Value::from),
                ))
            }
            "review" => {
                let Some(workspace_id) = text(&item, "workspaceId").filter(|id| !id.is_empty())
                else {
                    return Ok(Some(Value::Null));
                };
                let workspace =
                    eo_core::core::repo::projects::get_workspace(connection, workspace_id)
                        .map_err(|error| error.to_string())?;
                let opens = workspace.is_some_and(|workspace| {
                    workspace["kind"].as_str() == Some(GIT_WORKTREE_KIND)
                        && eo_core::ported::js::truthy(&workspace["config"]["forgeOpenPr"])
                });
                Ok((!opens).then_some(Value::Null))
            }
            _ => Ok(Some(Value::Null)),
        }
    });
    answer.transpose()
}

/// `context.dependencyNotes({ itemId })`: `stackedDependencyNotes(db, item)` (EO-780): `{}` for an
/// item stacked on nothing (or on a dependency since deleted), else where the dependency stands,
/// by its key, with the branch the item's is built on (`itemBranchName`).
pub async fn dependency_notes(
    store: &eo_core::core::store::Store,
    args: &Value,
) -> Result<Value, String> {
    let read_out = read(store, |connection| {
        let item = require_item(connection, args.get("itemId").unwrap_or(&Value::Null))?;
        let id = text(&item, "id").unwrap_or_default();
        let git = eo_core::ported::registry::read_git_state(
            eo_core::ported::registry::git_extension(connection, id)?.as_ref(),
        );
        let Some(stacked_on) = git.stacked_on else {
            return Ok(None);
        };
        let Some(dependency) = eo_core::core::store::items::get_item(connection, &stacked_on)
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        let step = match text(&dependency, "stepId") {
            None => None,
            Some(step_id) => Some(
                eo_core::core::repo::pipelines::get_step(connection, step_id)
                    .map_err(|error| error.to_string())?
                    .and_then(|step| text(&step, "name").map(str::to_owned))
                    .unwrap_or_else(|| step_id.to_owned()),
            ),
        };
        let finished = eo_core::core::repo::versions::finished_item_ids(
            connection,
            std::slice::from_ref(&dependency),
        )
        .map_err(|error| error.to_string())?
        .contains(&dependency["id"]);
        Ok(Some((dependency, step, finished)))
    })?;
    let Some((dependency, step, finished)) = read_out else {
        return Ok(json!({}));
    };
    let branch = crate::workspace::work_name::item_branch_name(store, &dependency)
        .await
        .map_err(|thrown| thrown.0)?;
    let at = step.map_or_else(String::new, |step| format!(" It is at \"{step}\"."));
    let built = format!(
        "Your branch is built on its branch, `{branch}`, so its commits are under yours until it merges; EO restacks yours onto it whenever it moves."
    );
    let note = if finished {
        format!("finished, but its branch has not merged yet.{at} {built}")
    } else {
        format!("not finished yet.{at} {built}")
    };
    let mut notes = serde_json::Map::new();
    notes.insert(js_string(&dependency["key"]), Value::String(note));
    Ok(Value::Object(notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_fence_is_closed() {
        assert_eq!(close_cut_fence("```diff\n+a"), "```diff\n+a\n```");
        assert_eq!(close_cut_fence("````\n```\n````\nx"), "````\n```\n````\nx");
        assert_eq!(close_cut_fence("  ~~~\n```"), "  ~~~\n```\n~~~");
        assert_eq!(close_cut_fence("plain"), "plain");
    }

    #[test]
    fn names_are_listed_as_prose() {
        let names = ["lint".to_owned(), "build".to_owned(), "format".to_owned()];
        let refs: Vec<&String> = names.iter().collect();
        assert_eq!(listed(&refs[..1]), "lint");
        assert_eq!(listed(&refs[..2]), "lint or build");
        assert_eq!(listed(&refs), "lint, build or format");
    }
}
