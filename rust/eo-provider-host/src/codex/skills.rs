//! The skills a Codex turn is given (EO-207, EO-715, EO-919): written into the worktree where
//! Codex's agent reads them (`agentAttachments/worktreeSkills.ts`), named in the prompt, and
//! said in a `skills_delivered` event — this backend has no plugin loader to point at a
//! generated directory, so the adapter delivers them itself, per turn.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::attachments::{
    DeliveredSkill, SkillChanges, skill_changes_between, skill_changes_section, skill_content_hash,
    skills_offered,
};
use crate::text::js_order;

pub const WORKTREE_AGENT_DIRECTORY: &str = ".agent";
pub const WORKTREE_SKILLS_SUBDIRECTORY: &str = "skills";
pub const WORKTREE_SKILLS_PATH: &str = ".agent/skills";
const OWNERSHIP_MARKER: &str = ".eo-delivered";
const OWNERSHIP_SENTINEL: &str = "EO-DELIVERED-SKILL-FOLDER v1";
const OWNERSHIP_MARKER_MAX_BYTES: u64 = 4096;

fn marker_content() -> String {
    format!(
        "{OWNERSHIP_SENTINEL}\nEO wrote this folder from a skill attached to one of its agents, and replaces or removes it on the next dispatch.\nDelete this file and EO will leave the folder alone.\n"
    )
}

fn text<'a>(skill: &'a Value, key: &str) -> &'a str {
    skill.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `isDeliverable`.
fn is_deliverable(skill: &Value) -> bool {
    skill.get("enabled").and_then(Value::as_bool) == Some(true)
        && skill.get("archivedAt").is_none_or(Value::is_null)
}

/// `skillsForRun`: the skills whose scope takes in this run; an absent run is global only.
pub fn skills_for_run(skills: &[Value], run: Option<&Value>) -> Vec<Value> {
    let id = |key: &str| {
        run.and_then(|r| r.get(key))
            .filter(|v| !v.is_null())
            .cloned()
    };
    let (project, workspace) = (id("projectId"), id("workspaceId"));
    skills
        .iter()
        .filter(|skill| {
            let scope = skill.get("scope").cloned().unwrap_or(Value::Null);
            match scope.get("kind").and_then(Value::as_str) {
                Some("global") => true,
                Some("project") => project
                    .as_ref()
                    .is_some_and(|p| scope.get("projectId") == Some(p)),
                Some("workspace") => workspace
                    .as_ref()
                    .is_some_and(|w| scope.get("workspaceId") == Some(w)),
                _ => false,
            }
        })
        .cloned()
        .collect()
}

/// `deliverableSkills`: the enabled, unarchived ones, by slug.
pub fn deliverable_skills(skills: &[Value]) -> Vec<Value> {
    let mut kept: Vec<Value> = skills
        .iter()
        .filter(|s| is_deliverable(s))
        .cloned()
        .collect();
    kept.sort_by(|a, b| js_order(text(a, "slug"), text(b, "slug")));
    kept
}

/// `isSafeRelativePath`.
fn is_safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') {
        return false;
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    path.split(['/', '\\'])
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// `skillFiles`: `skills/<slug>/SKILL.md` and the skill's own files, by path.
fn skill_files(skill: &Value) -> Vec<(String, String)> {
    let slug = text(skill, "slug");
    if !is_safe_relative_path(slug) || slug.contains('/') {
        return Vec::new();
    }
    let directory = format!("skills/{slug}");
    let markdown =
        core_skillfrontmatter_rs::port::render_skill_markdown(skill.clone()).unwrap_or_default();
    let mut files = vec![(format!("{directory}/SKILL.md"), markdown)];
    for file in skill
        .get("files")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let path = text(file, "path");
        if !is_safe_relative_path(path) {
            continue;
        }
        files.push((
            format!("{directory}/{path}"),
            text(file, "content").to_string(),
        ));
    }
    files
}

/// `worktreeSupportingFiles`: every file but the instructions, which `skill_read` answers.
fn supporting_files(skill: &Value) -> Vec<(String, String)> {
    let instructions = format!("skills/{}/SKILL.md", text(skill, "slug"));
    skill_files(skill)
        .into_iter()
        .filter(|(path, _)| *path != instructions)
        .collect()
}

/// `deliveredSkillOf`.
pub fn delivered_skill_of(skill: &Value) -> DeliveredSkill {
    let prefix = format!("skills/{}/", text(skill, "slug"));
    let files: Vec<(String, String)> = skill_files(skill)
        .into_iter()
        .map(|(path, content)| (path[prefix.len().min(path.len())..].to_string(), content))
        .collect();
    DeliveredSkill {
        slug: text(skill, "slug").into(),
        name: text(skill, "name").into(),
        description: text(skill, "description").into(),
        content_hash: skill_content_hash(&files),
    }
}

/// What reached the worktree, and what did not and why.
pub struct Delivery {
    pub delivered: Vec<Value>,
    pub undelivered: Vec<(String, String)>,
}

enum Kind {
    Absent,
    Directory,
    Symlink,
    Other,
}

fn path_kind(path: &Path) -> Kind {
    match fs::symlink_metadata(path) {
        Err(_) => Kind::Absent,
        Ok(m) if m.file_type().is_symlink() => Kind::Symlink,
        Ok(m) if m.is_dir() => Kind::Directory,
        Ok(_) => Kind::Other,
    }
}

/// `eoOwnsSkillDirectory`.
fn eo_owns(directory: &Path) -> bool {
    let marker = directory.join(OWNERSHIP_MARKER);
    match fs::symlink_metadata(&marker) {
        Ok(m) if m.is_file() && m.len() <= OWNERSHIP_MARKER_MAX_BYTES => {
            fs::read_to_string(&marker)
                .is_ok_and(|t| t.starts_with(&format!("{OWNERSHIP_SENTINEL}\n")))
        }
        _ => false,
    }
}

fn undeliverable_root(root: &Path, skills_root: &Path) -> Option<String> {
    for (path, name) in [
        (root, WORKTREE_AGENT_DIRECTORY),
        (skills_root, WORKTREE_SKILLS_PATH),
    ] {
        match path_kind(path) {
            Kind::Absent => return None,
            Kind::Symlink => {
                return Some(format!(
                    "{name} in the checkout is a symbolic link rather than a directory, and EO does not follow one — it is not a directory EO made, and writing through it would put the skills outside the worktree"
                ));
            }
            Kind::Other => {
                return Some(format!(
                    "{name} in the checkout is a file rather than a directory, so there is nothing for EO to write into"
                ));
            }
            Kind::Directory => {}
        }
    }
    None
}

fn eo_owned_directories(skills_root: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(skills_root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && eo_owns(&e.path()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

fn io_message(error: &std::io::Error, syscall: &str, path: &Path) -> String {
    // Node words an fs failure `CODE: description, syscall 'path'`.
    let code = match error.kind() {
        std::io::ErrorKind::NotFound => "ENOENT: no such file or directory",
        std::io::ErrorKind::PermissionDenied => "EACCES: permission denied",
        std::io::ErrorKind::AlreadyExists => "EEXIST: file already exists",
        std::io::ErrorKind::NotADirectory => "ENOTDIR: not a directory",
        std::io::ErrorKind::IsADirectory => "EISDIR: illegal operation on a directory",
        std::io::ErrorKind::ReadOnlyFilesystem => "EROFS: read-only file system",
        _ => return error.to_string(),
    };
    format!("{code}, {syscall} '{}'", path.display())
}

/// What was written, and what was left out and why.
type Written = (Vec<Value>, Vec<(String, String)>);

/// `writeWorktreeSkills`.
pub fn write_worktree_skills(worktree: &str, skills: &[Value]) -> Delivery {
    let root = PathBuf::from(worktree).join(WORKTREE_AGENT_DIRECTORY);
    let skills_root = root.join(WORKTREE_SKILLS_SUBDIRECTORY);
    let deliverable: Vec<Value> = deliverable_skills(skills)
        .into_iter()
        .filter(|s| !skill_files(s).is_empty())
        .collect();
    let without_files: Vec<Value> = deliverable
        .iter()
        .filter(|s| supporting_files(s).is_empty())
        .cloned()
        .collect();
    let with_files: Vec<Value> = deliverable
        .iter()
        .filter(|s| !supporting_files(s).is_empty())
        .cloned()
        .collect();
    let answered = |delivered: Vec<Value>, undelivered: Vec<(String, String)>| Delivery {
        delivered: deliverable_skills(&[without_files.clone(), delivered].concat()),
        undelivered,
    };
    if let Some(refusal) = undeliverable_root(&root, &skills_root) {
        let undelivered = with_files
            .iter()
            .map(|s| (text(s, "slug").to_string(), refusal.clone()))
            .collect();
        return answered(Vec::new(), undelivered);
    }
    let written: Result<Written, String> = (|| {
        for slug in eo_owned_directories(&skills_root) {
            let path = skills_root.join(&slug);
            match fs::remove_dir_all(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io_message(&e, "rm", &path)),
            }
        }
        let mut undelivered = Vec::new();
        let mut delivered = Vec::new();
        for skill in &with_files {
            let slug = text(skill, "slug");
            if !matches!(path_kind(&skills_root.join(slug)), Kind::Absent) {
                undelivered.push((slug.to_string(), format!("{WORKTREE_SKILLS_PATH}/{slug} is already in the checkout and EO did not write it, so EO left it alone")));
                continue;
            }
            delivered.push(skill.clone());
        }
        let files: Vec<(String, String)> = deliverable_skills(&delivered)
            .iter()
            .flat_map(supporting_files)
            .collect();
        if files.is_empty() {
            let _ = fs::remove_dir(&skills_root);
            let _ = fs::remove_dir(&root);
            return Ok((Vec::new(), undelivered));
        }
        for skill in &delivered {
            let directory = skills_root.join(text(skill, "slug"));
            fs::create_dir_all(&directory).map_err(|e| io_message(&e, "mkdir", &directory))?;
            let marker = directory.join(OWNERSHIP_MARKER);
            fs::write(&marker, marker_content()).map_err(|e| io_message(&e, "open", &marker))?;
        }
        for (path, content) in &files {
            let target = root.join(path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| io_message(&e, "mkdir", parent))?;
            }
            fs::write(&target, content).map_err(|e| io_message(&e, "open", &target))?;
        }
        Ok((delivered, undelivered))
    })();
    match written {
        Ok((delivered, undelivered)) => answered(delivered, undelivered),
        Err(error) => {
            let reason =
                format!("EO could not write {WORKTREE_SKILLS_PATH} in the worktree: {error}");
            let undelivered = with_files
                .iter()
                .map(|s| (text(s, "slug").to_string(), reason.clone()))
                .collect();
            answered(Vec::new(), undelivered)
        }
    }
}

/// `warnAboutUndeliveredSkills`, as the line Node prints.
pub fn undelivered_warning(delivery: &Delivery, cwd: &str) -> Option<String> {
    if delivery.undelivered.is_empty() {
        return None;
    }
    let named: Vec<String> = delivery
        .undelivered
        .iter()
        .map(|(slug, reason)| format!("  - \"{slug}\": {reason}"))
        .collect();
    Some(format!(
        "[codex] {} attached skill(s) did not reach {cwd} and this turn runs without them:\n{}",
        delivery.undelivered.len(),
        named.join("\n")
    ))
}

/// `worktreeSkillsPromptSection`.
pub fn prompt_section(delivered: &[Value]) -> String {
    let offered: Vec<Value> = delivered
        .iter()
        .filter(|s| s.get("disableModelInvocation").and_then(Value::as_bool) != Some(true))
        .map(|s| json!({ "name": text(s, "slug"), "description": text(s, "description") }))
        .collect();
    desktop_agentattachments_rs::port::skills_prompt_section(
        Value::Array(offered),
        "When one of them fits what you are doing, load it by its name with the `skill_read` tool EO serves you on the MCP server it registers as `eo` (every backend spells a tool id its own way, so find it by that server name), and follow what it answers;".into(),
    )
    .unwrap_or_default()
}

/// What a turn is given of EO's skills: what it opens by saying, the slugs it may read, and
/// what its message is followed by.
pub struct Given {
    pub slugs: Vec<String>,
    pub offered: Vec<Value>,
    pub section: String,
    pub warning: Option<String>,
}

impl Given {
    pub fn to_json(&self) -> Value {
        json!({ "slugs": self.slugs, "offered": self.offered, "section": self.section, "warning": self.warning })
    }

    pub fn read(value: &Value) -> Self {
        Self {
            slugs: value
                .get("slugs")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            offered: value
                .get("offered")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            section: value
                .get("section")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            warning: None,
        }
    }
}

/// A start's skills: written, listed, and said (`start` in codex.ts).
pub fn for_start(cwd: &str, attached: &[Value], scope: Option<&Value>) -> Given {
    let skills = write_worktree_skills(cwd, &skills_for_run(attached, scope));
    let delivered: Vec<DeliveredSkill> = skills.delivered.iter().map(delivered_skill_of).collect();
    Given {
        slugs: skills
            .delivered
            .iter()
            .map(|s| text(s, "slug").to_string())
            .collect(),
        offered: skills_offered(&delivered, &SkillChanges::default()),
        section: prompt_section(&skills.delivered),
        warning: undelivered_warning(&skills, cwd),
    }
}

/// `resumedSkills`: a resumed turn's, with what changed since the run before.
pub fn for_resume(
    cwd: Option<&str>,
    attached: &[Value],
    scope: Option<&Value>,
    before: Option<&[Value]>,
) -> Given {
    let restored = cwd.map(|cwd| write_worktree_skills(cwd, &skills_for_run(attached, scope)));
    let warning = match (&restored, cwd) {
        (Some(restored), Some(cwd)) => undelivered_warning(restored, cwd),
        _ => None,
    };
    let delivered: Vec<DeliveredSkill> = restored
        .as_ref()
        .map(|r| r.delivered.iter().map(delivered_skill_of).collect())
        .unwrap_or_default();
    let changes = before
        .map(|b| skill_changes_between(b, &delivered))
        .unwrap_or_default();
    let listing = restored
        .as_ref()
        .map(|r| prompt_section(&r.delivered))
        .unwrap_or_default();
    let told = skill_changes_section(&changes);
    let section = [listing, told]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Given {
        slugs: delivered.iter().map(|s| s.slug.clone()).collect(),
        offered: skills_offered(&delivered, &changes),
        section,
        warning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(slug: &str, files: Value) -> Value {
        json!({ "id": slug, "slug": slug, "name": slug, "description": "d", "body": "Do it.", "files": files, "enabled": true, "archivedAt": null, "scope": { "kind": "global" } })
    }

    #[test]
    fn writes_owned_folders_and_leaves_others() {
        let worktree =
            std::env::temp_dir().join(format!("eo-worktree-skills-{}", std::process::id()));
        let _ = fs::remove_dir_all(&worktree);
        fs::create_dir_all(worktree.join(".agent/skills/taken")).unwrap();
        let skills = vec![
            skill("plain", json!([])),
            skill("with-file", json!([{ "path": "ref.md", "content": "x" }])),
            skill("taken", json!([{ "path": "ref.md", "content": "x" }])),
        ];
        let given = for_start(worktree.to_str().unwrap(), &skills, None);
        assert_eq!(given.slugs, vec!["plain", "with-file"]);
        assert_eq!(
            fs::read_to_string(worktree.join(".agent/skills/with-file/ref.md")).unwrap(),
            "x"
        );
        assert!(eo_owns(&worktree.join(".agent/skills/with-file")));
        assert!(given.warning.unwrap().contains("\"taken\""));
        assert_eq!(given.offered[0]["slugs"], json!(["plain", "with-file"]));
        let _ = fs::remove_dir_all(&worktree);
    }
}
