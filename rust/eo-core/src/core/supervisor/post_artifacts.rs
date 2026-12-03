//! What a run produced, kept on its item by the core (rust/W8.md R2): `engine.postArtifacts`,
//! which was the backend's while the attachment store was (`copyArtifactFilesInto`,
//! `composeOutputBody` and `postOutputComment`, `supervisor/runSupervisor.ts`, EO-298, EO-299).
//!
//! The files among the artifacts are copied into `<userData>/attachments` (the store S10b ported
//! for a run's own uploads), the output comment is posted over them with every text artifact in
//! its body, and the answer says whether every file was kept — which is what lets the supervisor
//! release the workspace after. A file that could not be kept is said in the comment rather than
//! dropped (invariant 8).

use std::path::PathBuf;
use std::rc::Rc;

use serde_json::{Value, json};

use super::run_attachments::RunFileStore;
use super::run_supervisor::Supervisor;
use super::seams::LocalFuture;

/// `engine.postArtifacts({ itemId, runId, author, artifacts })`.
pub fn post_artifacts(
    supervisor: Rc<Supervisor>,
    attachments: PathBuf,
    args: Value,
) -> LocalFuture<Result<Value, String>> {
    Box::pin(async move {
        let item = super::composition::require_item(&supervisor, &args["itemId"])?;
        let produced: Vec<Value> = args["artifacts"].as_array().cloned().unwrap_or_default();
        let files = RunFileStore { root: attachments };
        let copied = copy_artifact_files_into(&supervisor, &files, &produced);
        let mut input = json!({
            "itemId": item["id"],
            "runId": args["runId"],
            "author": args["author"],
            "body": format!("{}{}", compose_output_body(&produced), copied.notice),
            "parseBodyMentions": false,
        });
        if !copied.records.is_empty() {
            input["attachmentRecords"] = Value::Array(copied.records.clone());
        }
        crate::core::store::comments::post_output_comment(&supervisor.store, &input)
            .map_err(|error| error.0)?;
        Ok(json!({ "complete": copied.complete }))
    })
}

/// `CopiedArtifactFiles`.
pub struct Copied {
    pub records: Vec<Value>,
    pub notice: String,
    pub complete: bool,
}

/// What Node's `readFile` says when it cannot read a file.
fn read_error(path: &str, error: &std::io::Error) -> String {
    let code = eo_process::sys::error_code(error);
    let said = match code.as_str() {
        "ENOENT" => "no such file or directory",
        "EACCES" => "permission denied",
        "EISDIR" => return "EISDIR: illegal operation on a directory, read".into(),
        _ => return error.to_string(),
    };
    format!("{code}: {said}, open '{path}'")
}

/// `copyArtifactFilesInto(artifactStore, artifacts)`: the files among a run's artifacts, copied
/// into EO's attachment store.
pub fn copy_artifact_files_into(
    supervisor: &Supervisor,
    files: &RunFileStore,
    artifacts: &[Value],
) -> Copied {
    let mut records = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for file in artifacts
        .iter()
        .filter(|artifact| artifact.get("path").is_some())
    {
        let name = js_text(&file["name"]);
        let path = js_text(&file["path"]);
        let stored = std::fs::read(&path)
            .map_err(|error| read_error(&path, &error))
            .and_then(|data| {
                files.store_imported(&supervisor.store, &name, file["mediaType"].as_str(), &data)
            });
        match stored {
            Ok(record) => records.push(record),
            Err(error) => refused.push(format!("{name} — {error}")),
        }
    }
    let notice = match refused.len() {
        0 => String::new(),
        count => {
            let (which, are, them) = if count == 1 {
                ("one of these".to_owned(), "it is", "it")
            } else {
                (format!("{count} of these"), "they are", "them")
            };
            format!(
                "\n\nEO could not attach {which}, so {are} still where the run left {them}:\n\n{}",
                refused
                    .iter()
                    .map(|line| format!("- {line}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        }
    };
    Copied {
        records,
        notice,
        complete: refused.is_empty(),
    }
}

/// `${value}` of what the artifact says.
fn js_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// `render(artifact)`: prose as itself, anything else fenced with a fence longer than any run of
/// backticks inside it, a file by its name.
fn render(artifact: &Value) -> String {
    let Some(body) = artifact.get("body") else {
        return format!("`{}`", js_text(&artifact["name"]));
    };
    let body = js_text(body);
    let media = artifact["mediaType"].as_str();
    if media == Some("text/markdown") || media == Some("text/plain") {
        return body;
    }
    let mut longest = 0;
    let mut run = 0;
    for character in body.chars() {
        if character == '`' {
            run += 1;
            longest = usize::max(longest, run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(usize::max(3, longest + 1));
    let trimmed = body.strip_suffix('\n').unwrap_or(&body);
    format!(
        "{fence}{}\n{trimmed}\n{fence}",
        artifact
            .get("kind")
            .map_or_else(|| "undefined".into(), js_text)
    )
}

/// `composeOutputBody(artifacts)`: what a run produced, as the body of one output comment.
pub fn compose_output_body(artifacts: &[Value]) -> String {
    let (files, texts): (Vec<&Value>, Vec<&Value>) = artifacts
        .iter()
        .partition(|artifact| artifact.get("path").is_some());
    if files.is_empty() && texts.len() == 1 {
        return render(texts[0]);
    }
    let mut parts = Vec::new();
    if !files.is_empty() {
        let heading = if files.len() == 1 {
            "The file this run produced"
        } else {
            "The files this run produced"
        };
        parts.push(format!(
            "{heading}:\n\n{}",
            files
                .iter()
                .map(|file| format!("- {}", js_text(&file["name"])))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    for artifact in texts {
        parts.push(format!(
            "### {}\n\n{}",
            js_text(&artifact["name"]),
            render(artifact)
        ));
    }
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_text_artifact_is_the_body_and_nothing_else() {
        let diff =
            json!({ "name": "diff", "kind": "diff", "mediaType": "text/x-diff", "body": "+a\n" });
        assert_eq!(compose_output_body(&[diff]), "```diff\n+a\n```");
        let prose = json!({ "name": "notes", "kind": "text", "mediaType": "text/markdown", "body": "# Hi" });
        assert_eq!(compose_output_body(&[prose]), "# Hi");
    }

    #[test]
    fn the_fence_is_longer_than_any_run_of_backticks_inside() {
        let diff =
            json!({ "name": "d", "kind": "diff", "mediaType": "text/x-diff", "body": "````x" });
        assert_eq!(compose_output_body(&[diff]), "`````diff\n````x\n`````");
    }

    #[test]
    fn files_are_named_and_texts_headed() {
        let artifacts = [
            json!({ "name": "q3.csv", "kind": "file", "mediaType": "text/csv", "path": "/w/q3.csv" }),
            json!({ "name": "notes", "kind": "text", "mediaType": "text/plain", "body": "said" }),
        ];
        assert_eq!(
            compose_output_body(&artifacts),
            "The file this run produced:\n\n- q3.csv\n\n### notes\n\nsaid"
        );
    }
}
