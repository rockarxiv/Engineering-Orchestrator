//! `forge/reviewAppendix.ts` (F-06, rust/W8.md P2b): asking the reviewer for the pull request
//! description, through the dispatch context. What decides whether to ask is read here from the
//! store ([`prepare`]); the repository's template is then read through git ([`Asking::render`]).

use eo_core::core::unported::Deps;
use serde_json::Value;

use crate::answering::{require_item, text};
use crate::workspace::state::get_git_workspace;
use crate::workspace::work_name::{WorkNameKind, work_name_for};
use eo_core::core::supervisor::registry_answers::pack_meaning_in_force;

/// What a review's framing needs once the store has been read: the repository to read its
/// template from, and the paragraph about the work's name.
pub struct Asking {
    repo_path: String,
    base_branch: String,
    forge_kind: Option<String>,
    remote: String,
    template_path: Option<String>,
    naming: Vec<String>,
}

/// `reviewAppendix(db, item, action, role)`'s reading of the store: `Ok(None)` where the core
/// cannot vouch for `packMeaningInForce` (the question is Node's); `Ok(Some(Err(null)))` where
/// there is nothing to ask for; and what to ask with otherwise.
pub fn prepare(deps: Deps<'_>, args: &Value) -> Result<Option<Result<Asking, Value>>, String> {
    let action = crate::answering::js_string(args.get("action").unwrap_or(&Value::Null));
    let item = crate::answering::read(deps.store, |connection| {
        require_item(connection, args.get("itemId").unwrap_or(&Value::Null))
    })?;
    let workspace_id = text(&item, "workspaceId").unwrap_or_default();
    if action != "review" || workspace_id.is_empty() {
        return Ok(Some(Err(Value::Null)));
    }
    let role = args.get("role").and_then(Value::as_str);
    let id = text(&item, "id").unwrap_or_default();
    let meaning = crate::answering::read(deps.store, |connection| {
        pack_meaning_in_force(connection, id, role, &action)
    })?;
    match meaning {
        None => return Ok(None),
        Some(false) => return Ok(Some(Err(Value::Null))),
        Some(true) => {}
    }
    let workspace = get_git_workspace(deps.store, workspace_id).map_err(|thrown| thrown.0)?;
    let Some(workspace) = workspace
        .filter(|workspace| eo_core::ported::js::truthy(&workspace["config"]["forgeOpenPr"]))
    else {
        return Ok(Some(Err(Value::Null)));
    };
    let config = &workspace["config"];
    let field = |key: &str| config[key].as_str().unwrap_or_default().to_owned();
    let optional = |key: &str| config[key].as_str().map(str::to_owned);
    let key = text(&item, "key").unwrap_or_default();
    let name = work_name_for(deps.store, &item).map_err(|thrown| thrown.0)?;
    let naming = if name.kind == WorkNameKind::Reference {
        vec![
            String::new(),
            format!(
                "This pull request is filed under {}: refer to the work by that name. Do not mention {key}, its feature's key or any Jira key anywhere in `pull_request_body`.",
                name.value
            ),
        ]
    } else {
        Vec::new()
    };
    Ok(Some(Ok(Asking {
        repo_path: field("repoPath"),
        base_branch: field("baseBranch"),
        forge_kind: optional("forgeKind"),
        remote: field("forgeRemote"),
        template_path: optional("forgeTemplatePath"),
        naming,
    })))
}

impl Asking {
    /// `templateFor(...)`: the template's body, or none where the forge is unknown or the
    /// repository has none.
    async fn template(&self) -> Option<String> {
        let forge = match &self.forge_kind {
            Some(kind) => Some(kind.clone()),
            None => {
                crate::workspace::merge_state::guess_forge_from_remote(
                    &self.repo_path,
                    &self.remote,
                )
                .await
            }
        }?;
        super::template::find_template(
            &self.repo_path,
            &self.base_branch,
            &forge,
            self.template_path.as_deref(),
        )
        .await
        .body
    }

    /// The appendix: the request for a description, with the template to fill where there is one.
    pub async fn render(&self) -> String {
        let mut lines: Vec<String> = vec!["## If you approve".to_owned(), String::new()];
        let template = self.template().await;
        lines.push(match template {
            None => "Approving this opens a pull request. Return a `pull_request_body`: two or three paragraphs for someone who has not read the ticket — what changed, and why it is the right shape. Do not list the files; the diff already does.",
            Some(_) => "Approving this opens a pull request, and this repository has a template for one. Return it filled in as `pull_request_body` — keep every heading exactly as written, since the repository may check for them, and answer each from what you have just reviewed.",
        }.to_owned());
        lines.extend(self.naming.iter().cloned());
        lines.push(String::new());
        lines.push("Leave it out if you are rejecting.".to_owned());
        if let Some(template) = template {
            lines.extend([
                String::new(),
                "```markdown".to_owned(),
                template,
                "```".to_owned(),
            ]);
        }
        lines.join("\n")
    }
}
