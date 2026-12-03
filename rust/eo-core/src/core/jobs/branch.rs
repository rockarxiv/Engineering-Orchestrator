//! A branch that already exists, named for an item a job files (EO-753, a watch finding's
//! `existingBranch`): `existingBranchRefusal` (`roles/refine.ts`), `worksOnABranch`
//! (`supervisor/workspaceResolution.ts`), `branchNameProblem` (`@eo/core`'s `itemExtensions.ts`)
//! and `storyGitState`, the `git` extension the item is created with.

use rusqlite::Connection;
use serde_json::{Value, json};

use super::context::{self, GIT_WORKTREE_KIND};
use super::rows::{Fallible, as_text, one, text};

/// `NO_WORKSPACE`: a step's pick that says "no disk".
const NO_WORKSPACE: &str = "none";

/// `branchNameProblem(name)`: why git would not take this as a branch name, or `None`.
pub fn branch_name_problem(name: &str) -> Option<String> {
    let text = crate::ported::js_trim(name);
    if text.is_empty() {
        return Some("A branch name cannot be empty.".to_owned());
    }
    let refused = format!("\"{text}\" is not a branch name git would accept");
    if text.encode_utf16().count() > 255 {
        return Some(format!("{refused}: it is longer than 255 characters."));
    }
    if text.chars().any(js_whitespace) {
        return Some(format!("{refused}: it contains a space."));
    }
    if text.contains(['~', '^', ':', '?', '*', '[', '\\']) {
        return Some(format!("{refused}: it contains one of ~ ^ : ? * [ \\."));
    }
    if text.contains("..") || text.contains("@{") || text.contains("//") {
        return Some(format!("{refused}: it contains \"..\", \"@{{\" or \"//\"."));
    }
    if text.starts_with(['/', '-', '.']) {
        return Some(format!("{refused}: it starts with \"/\", \"-\" or \".\"."));
    }
    if text.ends_with('/') || text.ends_with('.') || text.ends_with(".lock") {
        return Some(format!(
            "{refused}: it ends with \"/\", \".\" or \".lock\"."
        ));
    }
    if text
        .chars()
        .any(|c| u32::from(c) < 0x20 || u32::from(c) == 0x7f)
    {
        return Some(format!("{refused}: it contains a control character."));
    }
    None
}

/// `/\s/`: JavaScript's whitespace, Unicode's spaces and line terminators and the BOM.
fn js_whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// What `worksOnABranch` reads off an item about to be created (`WorkspaceSubject`).
pub struct Subject<'a> {
    pub container: bool,
    pub workspace_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub step_id: &'a str,
}

/// `worksOnABranch(db, subject)`: whether its first run cuts a branch of a git repository — a
/// git workspace, in "Works on a branch" mode.
pub fn works_on_a_branch(connection: &Connection, subject: &Subject<'_>) -> Fallible<bool> {
    let step = one(
        connection,
        "SELECT workspace_id, workspace_mode, off_board FROM pipeline_steps WHERE id = ?1",
        &[text(subject.step_id)],
    )?;
    let pick = step.as_ref().and_then(|step| as_text(&step[0]));
    let off_board = step.as_ref().is_some_and(|step| context::flag(&step[2]));
    let workspace = match pick.as_deref() {
        Some(NO_WORKSPACE) => None,
        _ => {
            // `projectAnsweringFor`: the item's project, else its own workspace's.
            let own = match subject.workspace_id {
                None => None,
                Some(id) => context::workspace_row(connection, id)?,
            };
            let answering = subject
                .project_id
                .map(str::to_owned)
                .or_else(|| own.as_ref().and_then(|own| own.project_id.clone()));
            let picked = match pick.as_deref() {
                None => None,
                Some(id) => context::workspace_row(connection, id)?
                    .filter(|picked| picked.project_id == answering),
            };
            match (picked, own) {
                (Some(picked), _) => Some(picked),
                (None, Some(own)) => Some(own),
                (None, None) => match subject.project_id {
                    None => None,
                    Some(project) => context::project_workspace_rows(connection, project)?
                        .into_iter()
                        .next(),
                },
            }
        }
    };
    let mode = if subject.container || off_board {
        "read".to_owned()
    } else {
        step.as_ref()
            .and_then(|step| as_text(&step[1]))
            .unwrap_or_else(|| "isolated".to_owned())
    };
    Ok(
        workspace.is_some_and(|workspace| workspace.kind == GIT_WORKTREE_KIND)
            && mode == "isolated",
    )
}

/// `existingBranchRefusal(db, title, branch, subject)`.
pub fn existing_branch_refusal(
    connection: &Connection,
    title: &str,
    branch: &str,
    subject: &Subject<'_>,
) -> Fallible<Option<String>> {
    if let Some(problem) = branch_name_problem(branch) {
        return Ok(Some(format!(
            "\"{title}\" names an existing branch EO cannot use. {problem}"
        )));
    }
    if !works_on_a_branch(connection, subject)? {
        return Ok(Some(format!(
            "\"{title}\" names `{branch}` as the branch to work on, but it would land on a step that does not work on a branch of a git repository, so there is nothing to check it out in. Leave the branch out, or put it on a pipeline that works on a branch."
        )));
    }
    Ok(None)
}

/// `storyGitState({ existingBranch })`: what the item's `git` extension is created with.
pub fn story_git_state(existing_branch: &str) -> Value {
    json!({ "branch": existing_branch, "namedBranch": true })
}

/// `{ ...NO_GIT_STATE, ...git }`: the `git` extension's row, every field in the schema's order.
pub fn git_extension_row(git: &Value) -> Value {
    let mut row = json!({
        "branch": null,
        "pullRequest": null,
        "baseBranch": null,
        "namedBranch": false,
        "attachedAt": null,
        "reference": null,
        "reviewers": null,
        "stackedOn": null,
        "restacked": false,
        "pushedHead": null,
    });
    if let (Some(row), Some(given)) = (row.as_object_mut(), git.as_object()) {
        for (key, value) in given {
            row.insert(key.clone(), value.clone());
        }
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_name_is_held_to_what_git_takes() {
        assert_eq!(branch_name_problem("feature/x"), None);
        assert_eq!(
            branch_name_problem(" "),
            Some("A branch name cannot be empty.".to_owned())
        );
        assert_eq!(
            branch_name_problem("a b"),
            Some("\"a b\" is not a branch name git would accept: it contains a space.".to_owned())
        );
        assert_eq!(
            branch_name_problem("a..b"),
            Some("\"a..b\" is not a branch name git would accept: it contains \"..\", \"@{\" or \"//\".".to_owned())
        );
        assert_eq!(
            branch_name_problem("x.lock"),
            Some("\"x.lock\" is not a branch name git would accept: it ends with \"/\", \".\" or \".lock\".".to_owned())
        );
    }
}
