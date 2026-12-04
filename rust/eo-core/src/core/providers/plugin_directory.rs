//! `agentAttachments/pluginDirectory.ts`: the directory an agent's attached servers and skills
//! are delivered in for Claude (EO-107) — `.claude-plugin/plugin.json`, `.mcp.json` carrying
//! `mcpServers`, `skills/<slug>/SKILL.md` and the files a skill names — written under
//! `<userData>/tool-directories/<item>/<agent>`, never inside a worktree, and read back as a
//! turn is given it.
//!
//! **Names, never values.** A declared variable is written `${NAME}` and its value arrives in
//! the CLI's environment at spawn ([`super::server_environment`]); the administrative server
//! (invariant 11, only where [`super::admin_delivery`] granted it) is written as its URL and
//! `Authorization: Bearer ${EO_ADMIN_TOKEN}`. The files are compared byte for byte with the
//! TypeScript's in `apps/shell/tests/ported/dispatch_prep.rs` (rust/CORE.md's invariant-11 risk row).

use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::admin_delivery::{ADMIN_MCP_SERVER_NAME, AdminMcpDelivery};
use super::fingerprint::js_entries;
use super::paths::{code_unit_compare, dirname, join, locale_compare};
use super::seams::ask;
use crate::core::store::Outcome;
use crate::core::unported::Unported;

/// `TOOL_PLUGIN_NAME`.
pub const TOOL_PLUGIN_NAME: &str = "eo-attachments";

/// `qualifiedServerName(serverName)`.
pub fn qualified_server_name(server_name: &str) -> String {
    format!("plugin:{TOOL_PLUGIN_NAME}:{server_name}")
}

/// `qualifiedSkillName(slug)`.
pub fn qualified_skill_name(slug: &str) -> String {
    format!("{TOOL_PLUGIN_NAME}:{slug}")
}

/// JavaScript's truthiness.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `isDeliverable(row)`: enabled and not archived.
pub fn is_deliverable(row: &Value) -> bool {
    truthy(&row["enabled"]) && row["archivedAt"].is_null()
}

/// `isDeliverableMcpServer(server)` (`packages/core`): `isDeliverable`, and not a name EO has
/// reserved (EO-151).
pub fn is_deliverable_server(server: &Value) -> bool {
    core_schemas_mcpservers_rs::port::is_deliverable_mcp_server(server.clone())
        .is_ok_and(|deliverable| truthy(&deliverable))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// `deliverableAttachments(resolved)`: what is delivered out of what is attached; anything else
/// carried along passes through.
pub fn deliverable_attachments(resolved: &Value) -> Value {
    let mut out = resolved.as_object().cloned().unwrap_or_default();
    out.insert(
        "servers".into(),
        list(&resolved["servers"])
            .iter()
            .filter(|server| is_deliverable_server(server))
            .cloned()
            .collect(),
    );
    out.insert(
        "skills".into(),
        list(&resolved["skills"])
            .iter()
            .filter(|skill| is_deliverable(skill))
            .cloned()
            .collect(),
    );
    Value::Object(out)
}

/// One generated file: its path under the directory, and its whole content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginFile {
    pub path: String,
    pub content: String,
}

impl PluginFile {
    pub fn to_json(&self) -> Value {
        json!({ "path": self.path, "content": self.content })
    }
}

/// `isSafeRelativePath(path)`.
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

/// `JSON.stringify(value, null, 2)`.
fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn server_entry(server: &Value) -> Value {
    let config = &server["config"];
    if config["transport"] == "stdio" {
        let names = list(&server["envNames"]);
        let mut entry = Map::new();
        entry.insert("type".into(), json!("stdio"));
        entry.insert("command".into(), config["command"].clone());
        entry.insert("args".into(), config["args"].clone());
        if !names.is_empty() {
            let mut env = Map::new();
            for name in names {
                let name = name.as_str().unwrap_or_default();
                env.insert(name.to_owned(), json!(format!("${{{name}}}")));
            }
            entry.insert("env".into(), Value::Object(in_js_order(env)));
        }
        return Value::Object(entry);
    }
    json!({ "type": config["transport"], "url": config["url"], "headers": config["headers"] })
}

/// An object's keys as JavaScript holds them: integer-like keys first.
fn in_js_order(object: Map<String, Value>) -> Map<String, Value> {
    js_entries(&object)
        .into_iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn admin_server_entry(admin: &AdminMcpDelivery) -> Value {
    json!({
        "type": "http",
        "url": admin.url,
        "headers": { "Authorization": format!("Bearer ${{{}}}", admin.env_name) },
    })
}

/// `readServerEntry(value)`: one entry read back off disk, or `None`.
fn read_server_entry(value: &Value) -> Option<Value> {
    let entry = value.as_object()?;
    match entry.get("type").and_then(Value::as_str) {
        Some("stdio") => {
            let command = entry.get("command")?.as_str()?;
            let args: Vec<Value> = entry
                .get("args")
                .and_then(Value::as_array)
                .map(|args| args.iter().filter(|arg| arg.is_string()).cloned().collect())
                .unwrap_or_default();
            let mut read = Map::new();
            read.insert("type".into(), json!("stdio"));
            read.insert("command".into(), json!(command));
            read.insert("args".into(), Value::Array(args));
            if let Some(env) = entry
                .get("env")
                .filter(|env| env.is_object() || env.is_array())
            {
                read.insert("env".into(), env.clone());
            }
            Some(Value::Object(read))
        }
        Some(kind @ ("http" | "sse")) => {
            let url = entry.get("url")?.as_str()?;
            let headers = entry
                .get("headers")
                .filter(|headers| headers.is_object() || headers.is_array())
                .cloned()
                .unwrap_or_else(|| json!({}));
            Some(json!({ "type": kind, "url": url, "headers": headers }))
        }
        _ => None,
    }
}

/// `skillFiles(skill)`: its `SKILL.md`, and the files it says to read next.
pub fn skill_files(skill: &Value) -> Vec<PluginFile> {
    let slug = skill["slug"].as_str().unwrap_or_default();
    if !is_safe_relative_path(slug) || slug.contains('/') {
        return Vec::new();
    }
    let directory = format!("skills/{slug}");
    let mut files = vec![PluginFile {
        path: format!("{directory}/SKILL.md"),
        content: core_skillfrontmatter_rs::port::render_skill_markdown(skill.clone())
            .unwrap_or_default(),
    }];
    for file in list(&skill["files"]) {
        let path = file["path"].as_str().unwrap_or_default();
        if !is_safe_relative_path(path) {
            continue;
        }
        files.push(PluginFile {
            path: format!("{directory}/{path}"),
            content: file["content"].as_str().unwrap_or_default().to_owned(),
        });
    }
    files
}

fn sorted_by<'a>(values: &'a [Value], key: &str) -> Vec<&'a Value> {
    let mut sorted: Vec<&Value> = values.iter().collect();
    sorted.sort_by(|a, b| {
        locale_compare(
            a[key].as_str().unwrap_or_default(),
            b[key].as_str().unwrap_or_default(),
        )
    });
    sorted
}

/// `toolDirectoryFiles(resolved, admin)`: every file the directory holds, sorted by path.
pub fn tool_directory_files(resolved: &Value, admin: Option<&AdminMcpDelivery>) -> Vec<PluginFile> {
    let delivered = deliverable_attachments(resolved);
    let servers = list(&delivered["servers"]);
    let skills = list(&delivered["skills"]);
    if servers.is_empty() && skills.is_empty() && admin.is_none() {
        return Vec::new();
    }
    let manifest = json!({
        "name": TOOL_PLUGIN_NAME,
        "description": "The MCP servers and skills EO gave this agent.",
        "version": "0.0.0",
    });
    let mut files = vec![PluginFile {
        path: ".claude-plugin/plugin.json".into(),
        content: format!("{}\n", pretty(&manifest)),
    }];
    if !servers.is_empty() || admin.is_some() {
        let mut mcp_servers = Map::new();
        for server in sorted_by(servers, "name") {
            let name = server["name"].as_str().unwrap_or_default().to_owned();
            mcp_servers.insert(name, server_entry(server));
        }
        // Last, out of the sorted order, as `providers/claude.ts` puts `eo` last: the name is
        // reserved, so a catalogue row of that name loses to EO's own.
        if let Some(admin) = admin {
            mcp_servers.insert(ADMIN_MCP_SERVER_NAME.into(), admin_server_entry(admin));
        }
        let content = json!({ "mcpServers": Value::Object(in_js_order(mcp_servers)) });
        files.push(PluginFile {
            path: ".mcp.json".into(),
            content: format!("{}\n", pretty(&content)),
        });
    }
    for skill in sorted_by(skills, "slug") {
        files.extend(skill_files(skill));
    }
    files.sort_by(|a, b| locale_compare(&a.path, &b.path));
    files
}

/// `readdirSync(path, { withFileTypes: true })`: each name, whether a directory, whether a file
/// (a symbolic link is neither).
fn entries(path: &Path) -> Option<Vec<(String, bool, bool)>> {
    let read = fs::read_dir(path).ok()?;
    let mut out = Vec::new();
    for entry in read {
        let entry = entry.ok()?;
        let kind = entry.file_type().ok()?;
        out.push((
            entry.file_name().to_string_lossy().into_owned(),
            kind.is_dir(),
            kind.is_file(),
        ));
    }
    Some(out)
}

/// `readFileSync(path, "utf8")`.
fn read_text(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// `toolDirectorySkillNames(path)`.
pub fn tool_directory_skill_names(path: &str) -> Vec<String> {
    let Some(found) = entries(Path::new(&join(&[path, "skills"]))) else {
        return Vec::new();
    };
    let mut names: Vec<String> = found
        .into_iter()
        .filter(|(_, directory, _)| *directory)
        .map(|(name, _, _)| qualified_skill_name(&name))
        .collect();
    names.sort_by(|a, b| code_unit_compare(a, b));
    names
}

/// `skillContentHash(files)`.
pub fn skill_content_hash(files: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = files.iter().collect();
    sorted.sort_by(|a, b| code_unit_compare(&a.0, &b.0));
    let pairs: Vec<Value> = sorted
        .into_iter()
        .map(|(path, content)| json!([path, content]))
        .collect();
    Sha256::digest(Value::Array(pairs).to_string().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Every file under `folder`, recursively, by its path inside it; `None` if a directory cannot
/// be read.
fn files_under(folder: &Path, prefix: &str, out: &mut Vec<(String, String)>) -> Option<()> {
    for (name, directory, file) in entries(folder)? {
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if directory {
            files_under(&folder.join(&name), &relative, out)?;
        } else if file {
            out.push((relative, read_text(&folder.join(&name))?));
        }
    }
    Some(())
}

/// The frontmatter lines of a `SKILL.md`: everything before the first `\n---\n`, by line.
fn frontmatter(markdown: &str) -> Vec<&str> {
    markdown
        .split("\n---\n")
        .next()
        .unwrap_or_default()
        .split('\n')
        .collect()
}

fn yaml_unquoted(scalar: &str) -> Option<String> {
    core_skillfrontmatter_rs::port::yaml_unquoted(scalar.to_owned())
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
}

/// `toolDirectorySkills(path)`: each skill folder as a `DeliveredSkill` (EO-919).
pub fn tool_directory_skills(path: &str) -> Vec<Value> {
    let mut delivered = Vec::new();
    for name in tool_directory_skill_names(path) {
        let slug = &name[TOOL_PLUGIN_NAME.len() + 1..];
        let folder = join(&[path, "skills", slug]);
        let mut files = Vec::new();
        if files_under(Path::new(&folder), "", &mut files).is_none() {
            continue;
        }
        let markdown = files
            .iter()
            .find(|(path, _)| path == "SKILL.md")
            .map(|(_, content)| content.as_str())
            .unwrap_or_default();
        let lines = frontmatter(markdown);
        let field = |prefix: &str| {
            lines
                .iter()
                .find(|line| line.starts_with(prefix))
                .and_then(|line| yaml_unquoted(&line[prefix.len()..]))
        };
        delivered.push(json!({
            "slug": slug,
            "name": field("  display-name: ").unwrap_or_else(|| slug.to_owned()),
            "description": field("description: ").unwrap_or_default(),
            "contentHash": skill_content_hash(&files),
        }));
    }
    delivered
}

/// `toolDirectorySkillsPromptSection(path)` (EO-602).
pub fn tool_directory_skills_prompt_section(path: &str) -> String {
    let mut offered = Vec::new();
    for name in tool_directory_skill_names(path) {
        let slug = &name[TOOL_PLUGIN_NAME.len() + 1..];
        let Some(markdown) = read_text(Path::new(&join(&[path, "skills", slug, "SKILL.md"])))
        else {
            continue;
        };
        let lines = frontmatter(&markdown);
        if lines.contains(&"disable-model-invocation: true") {
            continue;
        }
        let line = lines
            .iter()
            .find(|line| line.starts_with("description: "))
            .map(|line| &line["description: ".len()..])
            .unwrap_or_default();
        if let Some(description) = yaml_unquoted(line) {
            offered.push(json!({ "name": name, "description": description }));
        }
    }
    super::prompts::skills_prompt_section(
        &Value::Array(offered),
        "When one of them fits what you are doing, invoke it with the Skill tool by the name shown and follow it;",
    )
}

/// `readToolDirectoryServers(path)`: each delivered server by name, in the file's order.
pub fn read_tool_directory_servers(path: &str) -> Vec<(String, Value)> {
    let Some(text) = read_text(Path::new(&join(&[path, ".mcp.json"]))) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(servers) = parsed.get("mcpServers").and_then(Value::as_object) else {
        return Vec::new();
    };
    js_entries(servers)
        .into_iter()
        .filter_map(|(name, value)| read_server_entry(value).map(|entry| (name.clone(), entry)))
        .collect()
}

/// `toolDirectoryMcpConfigPath(path)`.
pub fn tool_directory_mcp_config_path(path: &str) -> Option<String> {
    let file = join(&[path, ".mcp.json"]);
    Path::new(&file).exists().then_some(file)
}

/// `toolDirectoryServerToolPrefixes(path)`.
pub fn tool_directory_server_tool_prefixes(path: &str) -> Vec<String> {
    let mut prefixes: Vec<String> = read_tool_directory_servers(path)
        .into_iter()
        .map(|(name, _)| format!("mcp__{name}"))
        .collect();
    prefixes.sort_by(|a, b| code_unit_compare(a, b));
    prefixes
}

/// `WrittenToolDirectory`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenToolDirectory {
    pub path: String,
    pub server_names: Vec<String>,
    pub skill_names: Vec<String>,
}

impl WrittenToolDirectory {
    pub fn to_json(&self) -> Value {
        json!({ "path": self.path, "serverNames": self.server_names, "skillNames": self.skill_names })
    }
}

/// `alreadyWritten(path, files)`: every intended file there with the same bytes, and nothing
/// else.
fn already_written(path: &str, files: &[PluginFile]) -> bool {
    fn walk(directory: &Path, prefix: &str, files: &[PluginFile], found: &mut Vec<String>) -> bool {
        let Some(listed) = entries(directory) else {
            return false;
        };
        for (name, is_directory, _) in listed {
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if is_directory {
                if !walk(&directory.join(&name), &relative, files, found) {
                    return false;
                }
                continue;
            }
            let Some(intended) = files.iter().find(|file| file.path == relative) else {
                return false;
            };
            if read_text(&directory.join(&name)).as_deref() != Some(intended.content.as_str()) {
                return false;
            }
            if !found.contains(&relative) {
                found.push(relative);
            }
        }
        true
    }
    let mut found = Vec::new();
    walk(Path::new(path), "", files, &mut found) && found.len() == files.len()
}

/// `rmSync(path, { recursive: true, force: true })`.
pub(crate) fn remove_all(path: &str) {
    let path = Path::new(path);
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            let _ = fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = fs::remove_file(path);
        }
        Err(_) => {}
    }
}

/// `writeToolDirectory(path, resolved, admin)`: written, or removed and `None` when there is
/// nothing to deliver; untouched when it already holds exactly this.
pub fn write_tool_directory(
    path: &str,
    resolved: &Value,
    admin: Option<&AdminMcpDelivery>,
) -> Outcome<Option<WrittenToolDirectory>> {
    let files = tool_directory_files(resolved, admin);
    if files.is_empty() {
        remove_all(path);
        return Ok(None);
    }
    if !already_written(path, &files) {
        remove_all(path);
        for file in &files {
            let target = join(&[path, &file.path]);
            fs::create_dir_all(dirname(&target))
                .and_then(|()| fs::write(&target, file.content.as_bytes()))
                .map_err(|error| crate::core::store::Thrown(error.to_string()))?;
        }
    }
    let delivered = deliverable_attachments(resolved);
    let mut server_names: Vec<String> = list(&delivered["servers"])
        .iter()
        .map(|server| server["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    if admin.is_some() {
        server_names.push(ADMIN_MCP_SERVER_NAME.into());
    }
    server_names.sort_by(|a, b| code_unit_compare(a, b));
    let mut skill_names: Vec<String> = list(&delivered["skills"])
        .iter()
        .map(|skill| qualified_skill_name(skill["slug"].as_str().unwrap_or_default()))
        .collect();
    skill_names.sort_by(|a, b| code_unit_compare(a, b));
    Ok(Some(WrittenToolDirectory {
        path: path.to_owned(),
        server_names,
        skill_names,
    }))
}

/// `toolDirectoryPath(root, itemId, agentId)`.
pub fn tool_directory_path(root: &str, item_id: &str, agent_id: &str) -> String {
    join(&[root, item_id, agent_id])
}

/// `writeAgentToolDirectory(db, { root, itemId, agentId, scope, admin })`: from what the agent
/// has attached now, narrowed to the run's scope (EO-470), the resolver asked.
pub fn write_agent_tool_directory(
    unported: &dyn Unported,
    root: &str,
    item_id: &str,
    agent_id: &str,
    scope: &Value,
    admin: Option<&AdminMcpDelivery>,
) -> Outcome<Option<WrittenToolDirectory>> {
    let resolved = ask(
        unported,
        "resolveAgentAttachmentsForRun",
        vec![json!(agent_id), scope.clone()],
    )?;
    write_tool_directory(
        &tool_directory_path(root, item_id, agent_id),
        &resolved,
        admin,
    )
}

/// `releaseItemToolDirectories(root, itemId)`.
pub fn release_item_tool_directories(root: &str, item_id: &str) {
    remove_all(&join(&[root, item_id]));
}
