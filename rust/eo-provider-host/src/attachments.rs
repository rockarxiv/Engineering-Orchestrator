//! What an adapter reads out of the directory EO generated for a turn (EO-107), and the skills
//! it says a turn was given: the readers of `agentAttachments/pluginDirectory.ts`, with
//! `agentAttachments/skillChanges.ts` and `providers/skillUsage.ts`. The directory itself is
//! still written by the TypeScript dispatch, which reads the agent's attachments out of the
//! database; what the adapter makes of it is here.

use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::paths;
use crate::text::{js_order, json_stringify};

/// The name EO gives the generated plugin, so every skill is offered as `eo-attachments:<slug>`.
pub const TOOL_PLUGIN_NAME: &str = "eo-attachments";

/// `qualifiedSkillName`.
pub fn qualified_skill_name(slug: &str) -> String {
    format!("{TOOL_PLUGIN_NAME}:{slug}")
}

/// One skill as the directory holds it (`DeliveredSkill`).
#[derive(Debug, Clone, PartialEq)]
pub struct DeliveredSkill {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub content_hash: String,
}

/// One skill as a change names it (`ListedSkill`).
#[derive(Debug, Clone, PartialEq)]
pub struct ListedSkill {
    pub slug: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkillChanges {
    pub added: Vec<ListedSkill>,
    pub changed: Vec<ListedSkill>,
    pub removed: Vec<ListedSkill>,
}

impl SkillChanges {
    pub fn any(&self) -> bool {
        !(self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty())
    }

    fn slugs(&self) -> Value {
        let slugs = |list: &[ListedSkill]| list.iter().map(|s| json!(s.slug)).collect::<Vec<_>>();
        json!({ "added": slugs(&self.added), "changed": slugs(&self.changed), "removed": slugs(&self.removed) })
    }
}

/// `readdirSync(path, { withFileTypes: true })`, as names and whether each is a directory (a
/// symbolic link is neither file nor directory, as a `Dirent` says).
fn entries(path: &Path) -> Option<Vec<(String, bool, bool)>> {
    let read = fs::read_dir(path).ok()?;
    let mut out = Vec::new();
    for entry in read.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        out.push((
            entry.file_name().to_string_lossy().into_owned(),
            kind.is_dir(),
            kind.is_file(),
        ));
    }
    Some(out)
}

/// `toolDirectorySkillNames`: every skill folder, qualified, sorted.
pub fn skill_names(directory: &str) -> Vec<String> {
    let Some(found) = entries(Path::new(&paths::join(&[directory, "skills"]))) else {
        return Vec::new();
    };
    let mut names: Vec<String> = found
        .into_iter()
        .filter(|(_, dir, _)| *dir)
        .map(|(name, _, _)| qualified_skill_name(&name))
        .collect();
    names.sort_by(|a, b| js_order(a, b));
    names
}

fn slug_of(name: &str) -> &str {
    &name[TOOL_PLUGIN_NAME.len() + 1..]
}

/// Every file under `folder`, by its path relative to it with `/`, read as UTF-8.
fn files_under(folder: &Path, prefix: &str, out: &mut Vec<(String, String)>) -> Option<()> {
    for (name, dir, file) in entries(folder)? {
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let full = folder.join(&name);
        if dir {
            files_under(&full, &relative, out)?;
        } else if file {
            let bytes = fs::read(&full).ok()?;
            out.push((relative, String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
    Some(())
}

/// `skillContentHash`: SHA-256 of the files, sorted by path, as `JSON.stringify` writes them.
pub fn skill_content_hash(files: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = files.iter().collect();
    sorted.sort_by(|a, b| js_order(&a.0, &b.0));
    let value = Value::Array(sorted.iter().map(|(p, c)| json!([p, c])).collect());
    let digest = Sha256::digest(json_stringify(&value).as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// `yamlUnquoted`, through the gated port.
fn yaml_unquoted(scalar: &str) -> Option<String> {
    match core_skillfrontmatter_rs::port::yaml_unquoted(scalar.to_string()) {
        Ok(Value::String(s)) => Some(s),
        _ => None,
    }
}

/// The front matter of a `SKILL.md`, as lines: what comes before the first `\n---\n`.
fn front_matter(markdown: &str) -> Vec<&str> {
    markdown
        .split("\n---\n")
        .next()
        .unwrap_or("")
        .split('\n')
        .collect()
}

/// `toolDirectorySkills`: the skills the directory offers, with what each says of itself.
pub fn delivered_skills(directory: &str) -> Vec<DeliveredSkill> {
    let mut delivered = Vec::new();
    for name in skill_names(directory) {
        let slug = slug_of(&name).to_string();
        let folder = paths::join(&[directory, "skills", &slug]);
        let mut files = Vec::new();
        if files_under(Path::new(&folder), "", &mut files).is_none() {
            continue;
        }
        let markdown = files
            .iter()
            .find(|(p, _)| p == "SKILL.md")
            .map(|(_, c)| c.as_str())
            .unwrap_or("");
        let lines = front_matter(markdown);
        let field = |prefix: &str| {
            lines
                .iter()
                .find(|line| line.starts_with(prefix))
                .and_then(|line| yaml_unquoted(&line[prefix.len()..]))
        };
        delivered.push(DeliveredSkill {
            name: field("  display-name: ").unwrap_or_else(|| slug.clone()),
            description: field("description: ").unwrap_or_default(),
            content_hash: skill_content_hash(&files),
            slug,
        });
    }
    delivered
}

/// `toolDirectorySkillsPromptSection`: the Skills section a fresh turn's prompt ends with.
pub fn skills_prompt_section(directory: &str) -> String {
    let mut offered = Vec::new();
    for name in skill_names(directory) {
        let slug = slug_of(&name);
        let Ok(bytes) = fs::read(paths::join(&[directory, "skills", slug, "SKILL.md"])) else {
            continue;
        };
        let markdown = String::from_utf8_lossy(&bytes).into_owned();
        let lines = front_matter(&markdown);
        if lines.contains(&"disable-model-invocation: true") {
            continue;
        }
        let raw = lines
            .iter()
            .find(|l| l.starts_with("description: "))
            .map(|l| &l["description: ".len()..])
            .unwrap_or("");
        if let Some(description) = yaml_unquoted(raw) {
            offered.push(json!({ "name": name, "description": description }));
        }
    }
    desktop_agentattachments_rs::port::skills_prompt_section(
        Value::Array(offered),
        "When one of them fits what you are doing, invoke it with the Skill tool by the name shown and follow it;".to_string(),
    )
    .unwrap_or_default()
}

/// Whether a key is an array index, which JavaScript lists before every other key of an object.
fn array_index(key: &str) -> Option<u32> {
    if key.is_empty()
        || (key.len() > 1 && key.starts_with('0'))
        || !key.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    key.parse::<u32>().ok().filter(|n| *n != u32::MAX)
}

/// An object's keys in the order `Object.keys` gives them.
pub fn js_keys(object: &Map<String, Value>) -> Vec<&String> {
    let mut indexes: Vec<(u32, &String)> = object
        .keys()
        .filter_map(|k| array_index(k).map(|n| (n, k)))
        .collect();
    indexes.sort_by_key(|(n, _)| *n);
    let mut keys: Vec<&String> = indexes.into_iter().map(|(_, k)| k).collect();
    keys.extend(object.keys().filter(|k| array_index(k).is_none()));
    keys
}

/// `readServerEntry`: one `.mcp.json` entry as EO wrote it, or `None`.
fn read_server_entry(value: &Value) -> Option<Value> {
    let entry = value.as_object()?;
    match entry.get("type").and_then(Value::as_str) {
        Some("stdio") => {
            let command = entry.get("command")?.as_str()?;
            let args: Vec<Value> = entry
                .get("args")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter(|x| x.is_string()).cloned().collect())
                .unwrap_or_default();
            let mut out = Map::new();
            out.insert("type".into(), json!("stdio"));
            out.insert("command".into(), json!(command));
            out.insert("args".into(), Value::Array(args));
            if let Some(env) = entry.get("env").filter(|e| e.is_object() || e.is_array()) {
                out.insert("env".into(), env.clone());
            }
            Some(Value::Object(out))
        }
        Some(kind @ ("http" | "sse")) => {
            let url = entry.get("url")?.as_str()?;
            let headers = entry
                .get("headers")
                .filter(|h| h.is_object() || h.is_array())
                .cloned()
                .unwrap_or_else(|| json!({}));
            Some(json!({ "type": kind, "url": url, "headers": headers }))
        }
        _ => None,
    }
}

/// `readToolDirectoryServers`: the servers the directory's `.mcp.json` names, by name.
pub fn read_servers(directory: &str) -> Vec<(String, Value)> {
    let Ok(text) = fs::read_to_string(paths::join(&[directory, ".mcp.json"])) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(servers) = parsed.get("mcpServers").and_then(Value::as_object) else {
        return Vec::new();
    };
    js_keys(servers)
        .into_iter()
        .filter_map(|name| {
            read_server_entry(&servers[name.as_str()]).map(|entry| (name.clone(), entry))
        })
        .collect()
}

/// `toolDirectoryMcpConfigPath`.
pub fn mcp_config_path(directory: &str) -> Option<String> {
    let file = paths::join(&[directory, ".mcp.json"]);
    Path::new(&file).exists().then_some(file)
}

/// `toolDirectoryServerToolPrefixes`: `mcp__<name>` for each server, sorted.
pub fn server_tool_prefixes(directory: &str) -> Vec<String> {
    let mut prefixes: Vec<String> = read_servers(directory)
        .into_iter()
        .map(|(name, _)| format!("mcp__{name}"))
        .collect();
    prefixes.sort_by(|a, b| js_order(a, b));
    prefixes
}

/// `oneLine`, through the gated port.
fn one_line(text: &str) -> String {
    desktop_agentattachments_rs::port::one_line(text.to_string()).unwrap_or_default()
}

fn listed(slug: &str, name: &str, description: &str) -> ListedSkill {
    ListedSkill {
        slug: slug.into(),
        name: name.into(),
        description: description.into(),
    }
}

/// `skillChangesBetween`: what was added, changed and removed since the run before.
pub fn skill_changes_between(before: &[Value], delivered: &[DeliveredSkill]) -> SkillChanges {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let then = |slug: &str| {
        before
            .iter()
            .rev()
            .find(|s| s.get("slug").and_then(Value::as_str) == Some(slug))
    };
    let mut sorted: Vec<&DeliveredSkill> = delivered.iter().collect();
    sorted.sort_by(|a, b| js_order(&a.slug, &b.slug));
    let mut changes = SkillChanges::default();
    for skill in sorted {
        match then(&skill.slug) {
            None => changes
                .added
                .push(listed(&skill.slug, &skill.name, &skill.description)),
            Some(was)
                if was.get("contentHash").and_then(Value::as_str)
                    != Some(skill.content_hash.as_str()) =>
            {
                changes
                    .changed
                    .push(listed(&skill.slug, &skill.name, &skill.description));
            }
            Some(_) => {}
        }
    }
    let mut removed: Vec<&Value> = before
        .iter()
        .filter(|s| {
            !delivered
                .iter()
                .any(|d| s.get("slug").and_then(Value::as_str) == Some(d.slug.as_str()))
        })
        .collect();
    removed.sort_by(|a, b| js_order(&text(a, "slug"), &text(b, "slug")));
    changes.removed = removed
        .into_iter()
        .map(|s| listed(&text(s, "slug"), &text(s, "name"), &text(s, "description")))
        .collect();
    changes
}

fn bullet(skill: &ListedSkill) -> String {
    let description = one_line(&skill.description);
    let tail = if description.is_empty() {
        String::new()
    } else {
        format!(" — {description}")
    };
    format!("- `{}` ({}){tail}", skill.slug, one_line(&skill.name))
}

/// `skillChangesSection`: what a resumed turn's message ends with when its skills moved.
pub fn skill_changes_section(changes: &SkillChanges) -> String {
    if !changes.any() {
        return String::new();
    }
    let mut lines: Vec<String> = vec![
        "## Your skills have changed".into(),
        String::new(),
        "EO has changed the skills it gives you since your last run on this item, so the list you were given when this conversation began is out of date. This is what changed:".into(),
    ];
    if !changes.added.is_empty() {
        lines.push(String::new());
        lines.push("Added — you can load these now, the way you load any of EO's skills:".into());
        lines.extend(changes.added.iter().map(bullet));
    }
    if !changes.changed.is_empty() {
        lines.push(String::new());
        lines.push("Changed — what you may have read of these is out of date. Load a changed skill again to see its current text before you follow it:".into());
        lines.extend(changes.changed.iter().map(bullet));
    }
    if !changes.removed.is_empty() {
        lines.push(String::new());
        lines
            .push("Removed — these are no longer available, and loading one will not work:".into());
        lines.extend(changes.removed.iter().map(bullet));
    }
    lines.join("\n")
}

/// `skillsOffered`: the `skills_delivered` event, or none.
pub fn skills_offered(delivered: &[DeliveredSkill], changes: &SkillChanges) -> Vec<Value> {
    let mut unique: Vec<&DeliveredSkill> = Vec::new();
    for skill in delivered {
        match unique.iter().position(|s| s.slug == skill.slug) {
            Some(at) => unique[at] = skill,
            None => unique.push(skill),
        }
    }
    unique.sort_by(|a, b| js_order(&a.slug, &b.slug));
    if unique.is_empty() && !changes.any() {
        return Vec::new();
    }
    let mut event = Map::new();
    event.insert("type".into(), json!("skills_delivered"));
    event.insert(
        "slugs".into(),
        json!(unique.iter().map(|s| s.slug.clone()).collect::<Vec<_>>()),
    );
    event.insert(
        "contentHashes".into(),
        json!(
            unique
                .iter()
                .map(|s| s.content_hash.clone())
                .collect::<Vec<_>>()
        ),
    );
    if changes.any() {
        event.insert("changes".into(), changes.slugs());
    }
    vec![Value::Object(event)]
}

/// `offeredSkills` (claude.ts): the event a turn opens with and the section its message ends
/// with, read off the directory as the turn opens.
pub fn offered_skills(directory: Option<&str>, before: Option<&[Value]>) -> (Vec<Value>, String) {
    let delivered = directory.map(delivered_skills).unwrap_or_default();
    let changes = before
        .map(|b| skill_changes_between(b, &delivered))
        .unwrap_or_default();
    (
        skills_offered(&delivered, &changes),
        skill_changes_section(&changes),
    )
}

/// `claudeSkillLoaded`: a `Skill` call naming one of EO's skills is that skill loaded.
pub fn claude_skill_loaded(name: &str, input: &Value) -> Vec<Value> {
    if name != "Skill" || !input.is_object() {
        return Vec::new();
    }
    let prefix = format!("{TOOL_PLUGIN_NAME}:");
    match input
        .get("skill")
        .and_then(Value::as_str)
        .and_then(|s| s.strip_prefix(prefix.as_str()))
    {
        Some(slug) if !slug.is_empty() => vec![json!({ "type": "skill_loaded", "slug": slug })],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_a_skill_as_the_typescript_does() {
        // sha256 of `[["SKILL.md","x"]]`, as `skillContentHash` computes it.
        let hash = skill_content_hash(&[("SKILL.md".into(), "x".into())]);
        let expected: String = Sha256::digest(br#"[["SKILL.md","x"]]"#)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hash, expected);
    }

    #[test]
    fn orders_keys_as_javascript_does() {
        let object: Map<String, Value> =
            serde_json::from_str(r#"{"b":1,"2":1,"a":1,"1":1,"01":1}"#).unwrap_or_default();
        let keys: Vec<&str> = js_keys(&object).into_iter().map(String::as_str).collect();
        assert_eq!(keys, ["1", "2", "b", "a", "01"]);
    }

    #[test]
    fn says_which_skills_changed() {
        let before = vec![
            json!({ "slug": "a", "name": "A", "description": "x", "contentHash": "1" }),
            json!({ "slug": "gone", "name": "G", "description": "", "contentHash": "1" }),
        ];
        let delivered = vec![
            DeliveredSkill {
                slug: "a".into(),
                name: "A".into(),
                description: "x".into(),
                content_hash: "2".into(),
            },
            DeliveredSkill {
                slug: "new".into(),
                name: "N".into(),
                description: "  two\n words ".into(),
                content_hash: "3".into(),
            },
        ];
        let changes = skill_changes_between(&before, &delivered);
        assert_eq!(changes.added.len(), 1);
        assert_eq!(changes.changed.len(), 1);
        assert_eq!(changes.removed.len(), 1);
        assert!(skill_changes_section(&changes).contains("- `new` (N) — two words"));
        assert!(
            skill_changes_section(&changes).contains("- `gone` (G)\n")
                || skill_changes_section(&changes).ends_with("- `gone` (G)")
        );
    }
}
