//! `createEoMcpService` and `answerEoTool`: what is listed, what is served, and every refusal,
//! in the order and the words of `eoServer.mjs`.

use crate::bridge::{self, WriteBridge};
use crate::db::{Db, Param, Val};
use crate::js;
use crate::json::{self, Json, Obj, Thrown};
use crate::jsstr::JsStr;
use crate::obj;
use crate::render::{self, Scope, SearchInput};
use base64::Engine;

pub const EO_MCP_SERVER_NAME: &str = "eo";
pub const EO_MCP_SERVER_VERSION: &str = "1.0.0";

const MEMORY_READ: &str = "memory_read";
const MEMORY_NOTE: &str = "memory_note";
const REPOSITORY_CHECKOUT: &str = "repository_checkout";
const SKILL_READ: &str = "skill_read";
const SKILL_WRITE_TOOLS: [&str; 5] = [
    "skill_view",
    "skill_create",
    "skill_patch",
    "skill_file_write",
    "skill_file_remove",
];
const MODULE_CHANGE_TOOLS: [&str; 3] = [
    "module_change_prepare",
    "module_change_edit",
    "module_change_freeze",
];
const CONFIG_TOOL_NAMES: [&str; 5] = [
    "pipeline_list",
    "pipeline_read",
    "agents_list",
    "agent_read",
    "runtimes_list",
];
/// `WRITES_THROUGH_EO`.
const WRITES_THROUGH_EO: [&str; 13] = [
    "comment",
    "attachment_add",
    MEMORY_NOTE,
    REPOSITORY_CHECKOUT,
    SKILL_READ,
    "skill_view",
    "skill_create",
    "skill_patch",
    "skill_file_write",
    "skill_file_remove",
    "module_change_prepare",
    "module_change_edit",
    "module_change_freeze",
];
/// `MAX_SEARCH_PATTERN`.
const MAX_SEARCH_PATTERN: usize = 200;

/// The tool definitions, as `scripts/rust-mcp-server.mjs --tools` took them from `eoServer.mjs`.
const TOOLS_JSON: &str = include_str!("tools.json");

/// `SKILL_TOOL_NOT_SERVED(name)`.
fn skill_tool_not_served(name: &JsStr) -> JsStr {
    js![
        "Only a learning review may write skills, so EO serves ",
        name,
        " to no other turn, and nothing was read or written."
    ]
}

/// `toolError`.
pub fn tool_error(code: &str, message: JsStr) -> Json {
    obj![
        ("isError", Json::Bool(true)),
        (
            "content",
            Json::Arr(vec![obj![
                ("type", Json::str("text")),
                ("text", Json::Str(js![code, ": ", &message]))
            ]])
        ),
        (
            "structuredContent",
            obj![(
                "error",
                obj![("code", Json::str(code)), ("message", Json::Str(message))]
            )]
        ),
    ]
}

fn text_result(text: JsStr) -> Json {
    obj![(
        "content",
        Json::Arr(vec![obj![
            ("type", Json::str("text")),
            ("text", Json::Str(text))
        ]])
    )]
}

/// `textOf`.
fn text_of(result: &Json) -> JsStr {
    let parts: Vec<JsStr> = match result.prop("content") {
        Some(Json::Arr(blocks)) => blocks
            .iter()
            .filter(|block| block.prop("type").is_some_and(|kind| kind.is_str("text")))
            .filter_map(|block| block.prop("text").and_then(Json::as_str).cloned())
            .collect(),
        _ => Vec::new(),
    };
    JsStr::join(&parts, "\n")
}

/// `withStructuredText`.
pub fn with_structured_text(result: Json) -> Json {
    let text = text_of(&result);
    let structured = result
        .prop("structuredContent")
        .and_then(Json::as_obj)
        .cloned();
    if text.is_empty() && structured.is_some() {
        return result;
    }
    let mut structured = structured.unwrap_or_default();
    if !text.is_empty() {
        structured.insert("text", Json::Str(text));
    }
    let mut out = result.as_obj().cloned().unwrap_or_default();
    out.insert("structuredContent", Json::Obj(structured));
    Json::Obj(out)
}

fn valid_object(value: &Json) -> Option<&Obj> {
    value.as_obj()
}

/// `validateSingleString`.
fn single_string<'a>(args: &'a Json, key: &str) -> Option<&'a JsStr> {
    let object = valid_object(args)?;
    if !object.has_only_keys(&[key]) {
        return None;
    }
    object
        .get(key)
        .and_then(Json::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn is_string_array(value: &Json) -> bool {
    matches!(value, Json::Arr(items) if items.iter().all(|item| matches!(item, Json::Str(_))))
}

/// `validateComment`.
fn validate_comment(args: &Json) -> bool {
    let Some(object) = valid_object(args) else {
        return false;
    };
    if !object.has_only_keys(&["body", "mentions", "kind", "options", "blocking"])
        || !matches!(object.get("body"), Some(Json::Str(_)))
    {
        return false;
    }
    if object
        .get("mentions")
        .is_some_and(|mentions| !is_string_array(mentions))
    {
        return false;
    }
    if object.get("kind").is_some_and(|kind| {
        !["note", "question", "decision", "approval"]
            .iter()
            .any(|allowed| kind.is_str(allowed))
    }) {
        return false;
    }
    if object
        .get("options")
        .is_some_and(|options| !is_string_array(options))
    {
        return false;
    }
    object
        .get("blocking")
        .is_none_or(|blocking| matches!(blocking, Json::Bool(_)))
}

/// `validateAttachmentAdd`.
fn validate_attachment_add(args: &Json) -> bool {
    let Some(object) = valid_object(args) else {
        return false;
    };
    if !object.has_only_keys(&["paths", "caption"]) {
        return false;
    }
    match object.get("paths") {
        Some(Json::Arr(paths))
            if !paths.is_empty()
                && paths
                    .iter()
                    .all(|path| matches!(path, Json::Str(text) if !text.is_empty())) => {}
        _ => return false,
    }
    object
        .get("caption")
        .is_none_or(|caption| matches!(caption, Json::Str(_)))
}

/// `fitsSchema`.
fn fits_schema(value: &Json, schema: &Json) -> bool {
    let kind = schema.prop("type");
    if kind.is_some_and(|kind| kind.is_str("string")) {
        return matches!(value, Json::Str(_));
    }
    if kind.is_some_and(|kind| kind.is_str("array")) {
        let items = schema.prop("items").cloned().unwrap_or(Json::Null);
        return matches!(value, Json::Arr(entries) if entries.iter().all(|entry| fits_schema(entry, &items)));
    }
    if kind.is_some_and(|kind| kind.is_str("object")) {
        let Some(object) = valid_object(value) else {
            return false;
        };
        let Some(properties) = schema.prop("properties").and_then(Json::as_obj) else {
            return false;
        };
        if !object
            .keys()
            .all(|key| properties.keys().any(|name| name == key))
        {
            return false;
        }
        if !properties.entries().iter().all(|(key, property)| {
            object
                .entries()
                .iter()
                .find(|(name, _)| name == key)
                .is_none_or(|(_, value)| fits_schema(value, property))
        }) {
            return false;
        }
        let required: Vec<&JsStr> = match schema.prop("required") {
            Some(Json::Arr(keys)) => keys.iter().filter_map(Json::as_str).collect(),
            _ => Vec::new(),
        };
        return required
            .iter()
            .all(|key| object.keys().any(|name| name == *key));
    }
    false
}

/// `describeArgs`.
fn describe_args(schema: &Json) -> JsStr {
    let parts: Vec<JsStr> = schema
        .prop("properties")
        .and_then(Json::as_obj)
        .map(|properties| {
            properties
                .entries()
                .iter()
                .map(|(key, property)| {
                    js![
                        "`",
                        key,
                        "`",
                        if property
                            .prop("type")
                            .is_some_and(|kind| kind.is_str("array"))
                        {
                            " (a list)"
                        } else {
                            ""
                        }
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    JsStr::join(&parts, ", ")
}

/// `parseMemoryScopes`.
pub fn parse_memory_scopes(raw: Option<&JsStr>) -> Vec<Scope> {
    let Some(raw) = raw.filter(|raw| !raw.is_empty()) else {
        return Vec::new();
    };
    let Ok(parsed) = json::parse(raw) else {
        return Vec::new();
    };
    let Json::Arr(items) = &parsed else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|scope| {
            let object = scope.as_obj()?;
            let kind = object.get("kind")?.as_str()?;
            if !(kind.eq_str("project") || kind.eq_str("workspace") || kind.eq_str("container")) {
                return None;
            }
            let id = object.get("id")?.as_str().filter(|id| !id.is_empty())?;
            let name = object.get("name")?.as_str()?;
            Some(Scope {
                kind: kind.clone(),
                id: id.clone(),
                name: name.clone(),
            })
        })
        .collect()
}

/// `parseSkillSlugs`.
pub fn parse_skill_slugs(raw: Option<&JsStr>) -> Vec<JsStr> {
    let Some(raw) = raw.filter(|raw| !raw.is_empty()) else {
        return Vec::new();
    };
    match &json::parse(raw) {
        Ok(Json::Arr(items)) => items
            .iter()
            .filter_map(Json::as_str)
            .filter(|slug| !slug.is_empty())
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// `parseWriteBridge`.
pub fn parse_write_bridge(raw: Option<&JsStr>) -> Option<WriteBridge> {
    let raw = raw.filter(|raw| !raw.is_empty())?;
    let parsed = json::parse(raw).ok()?;
    let object = parsed.as_obj()?;
    let url = object
        .get("url")?
        .as_str()
        .filter(|url| !url.is_empty())?
        .clone();
    let token = object
        .get("token")?
        .as_str()
        .filter(|token| !token.is_empty())?
        .clone();
    let module_changes = matches!(object.get("moduleChanges"), Some(Json::Bool(true)));
    let writes = match object.get("writes") {
        None => None,
        Some(Json::Arr(items)) => Some(
            items
                .iter()
                .map(|item| item.as_str().cloned())
                .collect::<Option<Vec<JsStr>>>()?,
        ),
        Some(_) => return None,
    };
    Some(WriteBridge {
        url,
        token,
        writes,
        module_changes,
    })
}

/// Everything `createEoMcpService` reads from its environment.
pub struct Environment {
    pub db_path: Option<JsStr>,
    pub enable_comment_tool: bool,
    pub enable_config_tools: bool,
    pub enable_full_thread: bool,
    pub runtime_root: Option<JsStr>,
    pub run_id: Option<JsStr>,
    pub run_directory: Option<JsStr>,
    pub memory_scopes: Option<JsStr>,
    pub enable_memory_note: bool,
    pub write_bridge: Option<JsStr>,
    pub skills: Option<JsStr>,
}

impl Environment {
    /// `process.env`, each value decoded as Node decodes it.
    pub fn from_process() -> Environment {
        let var = |name: &str| {
            std::env::var_os(name).map(|value| JsStr::from(value.to_string_lossy().as_ref()))
        };
        let flag = |name: &str| var(name).is_some_and(|value| value.eq_str("1"));
        Environment {
            db_path: var("EO_MCP_DB_PATH"),
            enable_comment_tool: flag("EO_MCP_COMMENT_ENABLED"),
            enable_config_tools: flag("EO_MCP_CONFIG_ENABLED"),
            enable_full_thread: flag("EO_MCP_FULL_THREAD_ENABLED"),
            runtime_root: var("EO_MCP_RUNTIME_ROOT"),
            run_id: var("EO_MCP_RUN_ID"),
            run_directory: var("EO_MCP_RUN_DIRECTORY"),
            memory_scopes: var("EO_MCP_MEMORY_SCOPES"),
            enable_memory_note: flag("EO_MCP_MEMORY_NOTE_ENABLED"),
            write_bridge: var("EO_MCP_WRITE_BRIDGE"),
            skills: var("EO_MCP_SKILLS"),
        }
    }
}

/// Which groups of tools `eoToolList` is asked for.
#[derive(Clone, Copy, Default)]
struct Listed {
    comment: bool,
    config: bool,
    full_thread: bool,
    attachment_add: bool,
    memory_read: bool,
    memory_note: bool,
    repository_checkout: bool,
    skill_read: bool,
    skill_tools: bool,
    module_changes: bool,
}

/// A tool's answer: made now, or made on another thread because the original awaits something
/// outside the process for it — the bridge, or the search worker.
pub enum Answer {
    Now(Result<Json, Thrown>),
    Later(Box<dyn FnOnce() -> Result<Json, Thrown> + Send>),
}

/// What one request comes to.
pub enum Handled {
    Nothing,
    Respond(Json),
    /// The id (absent for a notification), and the tool answer still to be made.
    Later(
        Option<Json>,
        Box<dyn FnOnce() -> Result<Json, Thrown> + Send>,
    ),
}

pub struct Service {
    db: Option<Db>,
    enable_comment_tool: bool,
    enable_config_tools: bool,
    enable_full_thread: bool,
    runtime_root: Option<JsStr>,
    attach: bool,
    memory_scopes: Vec<Scope>,
    writable: bool,
    bridge: Option<WriteBridge>,
    served: Option<Vec<JsStr>>,
    skill_tools: Vec<&'static str>,
    listed: Listed,
    groups: Obj,
}

/// `writeThroughEo`: the bridge's answer made into the tool's.
fn write_through_eo(bridge: Option<&WriteBridge>, tool: &str, args: &Json) -> Answer {
    let Some(bridge) = bridge.cloned() else {
        return Answer::Now(Ok(tool_error(
            "EO_UNREACHABLE",
            JsStr::from("EO gave this run nowhere to send what it writes, so nothing was written."),
        )));
    };
    let tool = tool.to_string();
    let args = args.clone();
    Answer::Later(Box::new(move || {
        Ok(bridge_answer(bridge::post(&bridge, &tool, &args)))
    }))
}

fn bridge_answer(answer: Result<bridge::Answer, Thrown>) -> Json {
    let answer = match answer {
        Ok(answer) => answer,
        Err(thrown) => {
            return tool_error(
                "EO_UNREACHABLE",
                js![
                    "EO did not answer, so nothing can be said to have been written (",
                    &JsStr::from(thrown.0),
                    ")."
                ],
            );
        }
    };
    if let Some(body) = answer.body.as_ref().and_then(Json::as_obj) {
        if matches!(body.get("ok"), Some(Json::Bool(true)))
            && let Some(Json::Str(text)) = body.get("text")
        {
            let data = body
                .get("data")
                .and_then(Json::as_obj)
                .cloned()
                .unwrap_or_default();
            return obj![
                (
                    "content",
                    Json::Arr(vec![obj![
                        ("type", Json::str("text")),
                        ("text", Json::Str(text.clone()))
                    ]])
                ),
                ("structuredContent", Json::Obj(data))
            ];
        }
        if matches!(body.get("ok"), Some(Json::Bool(false)))
            && let Some(Json::Str(problem)) = body.get("problem")
        {
            let code = match body.get("code") {
                Some(Json::Str(code)) if !code.is_empty() => code.to_lossy(),
                _ => "WRITE_REFUSED".to_string(),
            };
            return tool_error_js(&JsStr::from(code.as_str()), problem.clone());
        }
    }
    tool_error(
        "EO_UNREACHABLE",
        JsStr::from(format!(
            "EO answered in a way that does not say anything was written (HTTP {}).",
            answer.status
        )),
    )
}

/// `toolError` with a code that came from somewhere else, and so may not be UTF-8 clean.
fn tool_error_js(code: &JsStr, message: JsStr) -> Json {
    obj![
        ("isError", Json::Bool(true)),
        (
            "content",
            Json::Arr(vec![obj![
                ("type", Json::str("text")),
                ("text", Json::Str(js![code, ": ", &message]))
            ]])
        ),
        (
            "structuredContent",
            obj![(
                "error",
                obj![
                    ("code", Json::Str(code.clone())),
                    ("message", Json::Str(message))
                ]
            )]
        ),
    ]
}

/// A database value as `JSON.stringify` writes it in a result.
fn val_json(value: &Val) -> Option<Json> {
    match value {
        Val::Undefined => None,
        Val::Null => Some(Json::Null),
        Val::Num(number) => Some(Json::Num(*number)),
        Val::Str(text) => Some(Json::Str(text.clone())),
        Val::Bytes(bytes) => {
            let mut object = Obj::new();
            for (index, byte) in bytes.iter().enumerate() {
                object.insert(&index.to_string(), Json::Num(f64::from(*byte)));
            }
            Some(Json::Obj(object))
        }
    }
}

fn read_path(path: &Val) -> Option<Vec<u8>> {
    match path {
        Val::Str(text) => std::fs::read(text.to_lossy()).ok(),
        #[cfg(unix)]
        Val::Bytes(bytes) => {
            std::fs::read(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes)).ok()
        }
        _ => None,
    }
}

impl Service {
    /// `createEoMcpService()`.
    pub fn new(environment: Environment) -> Service {
        let db = environment
            .db_path
            .as_ref()
            .and_then(|path| Db::open(&path.to_lossy()));
        let attach = environment.run_id.as_ref().is_some_and(|id| !id.is_empty())
            && environment
                .run_directory
                .as_ref()
                .is_some_and(|directory| !directory.is_empty());
        let readable = parse_memory_scopes(environment.memory_scopes.as_ref());
        let bridge = parse_write_bridge(environment.write_bridge.as_ref());
        let served = bridge.as_ref().and_then(|bridge| bridge.writes.clone());
        let reviewable = !readable.is_empty() && bridge.is_some();
        let writable = !readable.is_empty()
            && served
                .as_ref()
                .map_or(environment.enable_memory_note, |served| {
                    served.iter().any(|tool| tool.eq_str(MEMORY_NOTE))
                });
        let skill_slugs = parse_skill_slugs(environment.skills.as_ref());
        let listed = Listed {
            comment: environment.enable_comment_tool,
            config: environment.enable_config_tools,
            full_thread: environment.enable_full_thread,
            attachment_add: attach,
            memory_read: !readable.is_empty(),
            memory_note: (!readable.is_empty() && environment.enable_memory_note) || reviewable,
            repository_checkout: bridge.is_some(),
            skill_read: !skill_slugs.is_empty(),
            skill_tools: reviewable,
            module_changes: bridge.as_ref().is_some_and(|bridge| bridge.module_changes),
        };
        let skill_tools = match &served {
            None => Vec::new(),
            Some(served) => SKILL_WRITE_TOOLS
                .iter()
                .copied()
                .filter(|tool| served.iter().any(|name| name.eq_str(tool)))
                .collect(),
        };
        let groups = json::parse(&JsStr::from(TOOLS_JSON))
            .ok()
            .and_then(|parsed| parsed.as_obj().cloned())
            .unwrap_or_default();
        Service {
            db,
            enable_comment_tool: environment.enable_comment_tool,
            enable_config_tools: environment.enable_config_tools,
            enable_full_thread: environment.enable_full_thread,
            runtime_root: environment.runtime_root,
            attach,
            memory_scopes: readable,
            writable,
            bridge,
            served,
            skill_tools,
            listed,
            groups,
        }
    }

    fn group(&self, name: &str) -> Vec<Json> {
        match self.groups.get(name) {
            Some(Json::Arr(tools)) => tools.clone(),
            _ => Vec::new(),
        }
    }

    /// `eoToolList(listed)`.
    pub fn tool_list(&self) -> Vec<Json> {
        let listed = self.listed;
        let mut tools = self.group("head");
        let mut add = |on: bool, name: &str| {
            if on {
                tools.extend(self.group(name));
            }
        };
        add(listed.attachment_add, "attachmentAdd");
        add(true, "tail");
        add(listed.repository_checkout, "repositoryCheckout");
        add(listed.skill_read, "skillRead");
        add(listed.memory_read, "memoryRead");
        add(listed.memory_note, "memoryNote");
        add(listed.skill_tools, "skillTools");
        add(listed.module_changes, "moduleChanges");
        add(listed.full_thread, "fullThread");
        add(listed.comment, "comment");
        add(listed.config, "config");
        tools
    }

    /// A listed tool's definition by name, from every group.
    fn definition(&self, name: &str) -> Option<Json> {
        self.groups
            .entries()
            .iter()
            .filter_map(|(_, group)| match group {
                Json::Arr(tools) => tools
                    .iter()
                    .find(|tool| {
                        tool.prop("name")
                            .is_some_and(|tool_name| tool_name.is_str(name))
                    })
                    .cloned(),
                _ => None,
            })
            .next()
    }

    /// `service.handle(request)`.
    pub fn handle(&self, request: &Json) -> Result<Handled, Thrown> {
        let Some(object) = request.as_obj() else {
            return Ok(Handled::Nothing);
        };
        if !object
            .get("jsonrpc")
            .is_some_and(|version| version.is_str("2.0"))
        {
            return Ok(Handled::Nothing);
        }
        let id = object.get("id").cloned();
        let method = object.get("method");
        let params = object.get("params");
        let respond = |result: Json| {
            let mut response = Obj::new();
            response.insert("jsonrpc", Json::str("2.0"));
            if let Some(id) = &id {
                response.insert("id", id.clone());
            }
            response.insert("result", result);
            Handled::Respond(Json::Obj(response))
        };
        let is = |name: &str| method.is_some_and(|method| method.is_str(name));
        if is("initialize") {
            let version = match params.and_then(|params| params.prop("protocolVersion")) {
                None | Some(Json::Null) => Json::str("2024-11-05"),
                Some(version) => version.clone(),
            };
            return Ok(respond(obj![
                ("protocolVersion", version),
                (
                    "capabilities",
                    obj![("tools", obj![("listChanged", Json::Bool(false))])]
                ),
                (
                    "serverInfo",
                    obj![
                        ("name", Json::str(EO_MCP_SERVER_NAME)),
                        ("version", Json::str(EO_MCP_SERVER_VERSION))
                    ]
                ),
            ]));
        }
        if is("ping") {
            return Ok(respond(Json::Obj(Obj::new())));
        }
        if is("tools/list") {
            return Ok(respond(obj![("tools", Json::Arr(self.tool_list()))]));
        }
        if is("tools/call") {
            let name = params.and_then(|params| params.prop("name"));
            let args = match params.and_then(|params| params.prop("arguments")) {
                None | Some(Json::Null) => Json::Obj(Obj::new()),
                Some(args) => args.clone(),
            };
            return Ok(match self.answer(name, &args)? {
                Answer::Now(result) => respond(with_structured_text(result?)),
                Answer::Later(work) => Handled::Later(
                    id.clone(),
                    Box::new(move || work().map(with_structured_text)),
                ),
            });
        }
        let Some(id) = id.clone() else {
            return Ok(Handled::Nothing);
        };
        Ok(Handled::Respond(obj![
            ("jsonrpc", Json::str("2.0")),
            ("id", id),
            (
                "error",
                obj![
                    ("code", Json::Num(-32601.0)),
                    ("message", Json::str("Method not found"))
                ]
            )
        ]))
    }

    /// `answerEoTool`. `Err` is what the original throws out of the handler, which its caller
    /// answers with a parse error.
    fn answer(&self, name: Option<&Json>, args: &Json) -> Result<Answer, Thrown> {
        let named = name.and_then(Json::as_str);
        let is = |candidate: &str| named.is_some_and(|name| name.eq_str(candidate));
        let now = |result: Json| Ok(Answer::Now(Ok(result)));
        let text = |value: JsStr| Ok(Answer::Now(Ok(text_result(value))));

        if let (Some(served), Some(name)) = (&self.served, named)
            && WRITES_THROUGH_EO.iter().any(|tool| name.eq_str(tool))
            && !served.contains(name)
        {
            let message = if SKILL_WRITE_TOOLS.iter().any(|tool| name.eq_str(tool)) {
                skill_tool_not_served(name)
            } else {
                js![
                    "This turn is not served ",
                    name,
                    ", so nothing was written."
                ]
            };
            return now(tool_error("TOOL_NOT_SERVED", message));
        }

        if let Some(name) =
            named.filter(|name| CONFIG_TOOL_NAMES.iter().any(|tool| name.eq_str(tool)))
        {
            if !self.enable_config_tools {
                return now(tool_error(
                    "TOOL_DISABLED",
                    js!["The ", name, " tool is not enabled for this role."],
                ));
            }
            let Some(db) = &self.db else {
                return now(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO's configuration store is unavailable."),
                ));
            };
            let no_arguments =
                |args: &Json| valid_object(args).is_some_and(|object| object.has_only_keys(&[]));
            let answer = if is("pipeline_list") {
                if !no_arguments(args) {
                    return now(tool_error(
                        "INVALID_ARGUMENT",
                        JsStr::from("pipeline_list takes no arguments."),
                    ));
                }
                render::render_pipeline_list(db).map(text_result)
            } else if is("pipeline_read") {
                let Some(pipeline_id) = single_string(args, "pipelineId") else {
                    return now(tool_error(
                        "INVALID_ARGUMENT",
                        JsStr::from("pipeline_read requires exactly one non-empty pipeline id."),
                    ));
                };
                render::render_pipeline(db, pipeline_id).map(|rendered| {
                    text_result(rendered.unwrap_or_else(|| {
                        js![
                            "No pipeline with id \"",
                            pipeline_id,
                            "\". Use pipeline_list for the ids that exist."
                        ]
                    }))
                })
            } else if is("agents_list") {
                if !no_arguments(args) {
                    return now(tool_error(
                        "INVALID_ARGUMENT",
                        JsStr::from("agents_list takes no arguments."),
                    ));
                }
                render::render_agents(db).map(text_result)
            } else if is("agent_read") {
                let Some(agent) = single_string(args, "name") else {
                    return now(tool_error(
                        "INVALID_ARGUMENT",
                        JsStr::from("agent_read requires exactly one non-empty agent name."),
                    ));
                };
                render::render_agent(db, agent).map(|rendered| {
                    text_result(rendered.unwrap_or_else(|| {
                        js![
                            "No agent named \"",
                            agent,
                            "\". Use agents_list for the names that exist."
                        ]
                    }))
                })
            } else {
                if !no_arguments(args) {
                    return now(tool_error(
                        "INVALID_ARGUMENT",
                        JsStr::from("runtimes_list takes no arguments."),
                    ));
                }
                render::render_runtimes(db, self.runtime_root.as_ref()).map(text_result)
            };
            return now(answer.unwrap_or_else(|_| {
                tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO could not read its configuration."),
                )
            }));
        }

        if is("comment") {
            if !self.enable_comment_tool {
                return now(tool_error(
                    "TOOL_DISABLED",
                    JsStr::from("The comment tool is not enabled for this role."),
                ));
            }
            if !validate_comment(args) {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from(
                        "comment requires a body and accepts only the advertised argument types.",
                    ),
                ));
            }
            return Ok(write_through_eo(self.bridge.as_ref(), "comment", args));
        }

        if is("item_detail") || is("ticket_detail") {
            let Some(key) = single_string(args, "key") else {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from("item_detail requires exactly one non-empty ticket key."),
                ));
            };
            let Some(db) = &self.db else {
                return now(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO's ticket store is unavailable."),
                ));
            };
            return match render::render_item(db, key, false) {
                Ok(rendered) => text(rendered.unwrap_or_else(|| {
                    js![
                        "No ticket with key \"",
                        key,
                        "\". Check the board listing for the keys that exist."
                    ]
                })),
                Err(_) => now(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO could not read the ticket store."),
                )),
            };
        }

        if is("thread_read") {
            if !self.enable_full_thread {
                return now(tool_error(
                    "TOOL_DISABLED",
                    JsStr::from(
                        "The whole-thread read is not enabled for this role. Use item_detail and comment_search.",
                    ),
                ));
            }
            let Some(key) = single_string(args, "key") else {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from("thread_read requires exactly one non-empty ticket key."),
                ));
            };
            let Some(db) = &self.db else {
                return now(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO's ticket store is unavailable."),
                ));
            };
            return match render::render_item(db, key, true) {
                Ok(rendered) => text(rendered.unwrap_or_else(|| {
                    js![
                        "No ticket with key \"",
                        key,
                        "\". Check the board listing for the keys that exist."
                    ]
                })),
                Err(_) => now(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO could not read the ticket store."),
                )),
            };
        }

        if is("comment_search") {
            return Ok(self.comment_search(args));
        }

        if is("comment_read") {
            let Some(comment_id) = single_string(args, "commentId") else {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from("comment_read requires exactly one non-empty comment ID."),
                ));
            };
            let Some(db) = &self.db else {
                return now(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO's comment store is unavailable."),
                ));
            };
            return match render::render_comment_subtree(db, comment_id) {
                Err(_) => now(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO could not read the comment store."),
                )),
                Ok(None) => now(tool_error(
                    "COMMENT_NOT_FOUND",
                    js!["No comment exists with ID \"", comment_id, "\"."],
                )),
                Ok(Some(rendered)) => text(rendered),
            };
        }

        if is("attachment_add") {
            if !self.attach {
                return now(tool_error(
                    "TOOL_DISABLED",
                    JsStr::from("This run has no workspace directory to attach files from."),
                ));
            }
            if !validate_attachment_add(args) {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from(
                        "attachment_add takes `paths`, a list of one to eight file paths, and an optional `caption`, and nothing else.",
                    ),
                ));
            }
            return Ok(write_through_eo(
                self.bridge.as_ref(),
                "attachment_add",
                args,
            ));
        }

        if is(REPOSITORY_CHECKOUT) {
            if self.bridge.is_none() {
                return now(tool_error(
                    "TOOL_DISABLED",
                    JsStr::from("This run is on no ticket EO can check a repository out for."),
                ));
            }
            if !self.listed.repository_checkout {
                return now(tool_error(
                    "TOOL_DISABLED",
                    JsStr::from("This turn is not served repository_checkout."),
                ));
            }
            let valid = valid_object(args).is_some_and(|object| {
                object.has_only_keys(&["repository", "branch"])
                    && matches!(object.get("repository"), Some(Json::Str(repository)) if !repository.trim().is_empty())
                    && matches!(object.get("branch"), Some(Json::Str(branch)) if !branch.trim().is_empty())
            });
            if !valid {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from(
                        "repository_checkout takes `repository`, a repository's name as your prompt lists it, and `branch`, and nothing else.",
                    ),
                ));
            }
            return Ok(write_through_eo(
                self.bridge.as_ref(),
                REPOSITORY_CHECKOUT,
                args,
            ));
        }

        if is(SKILL_READ) {
            if !self.listed.skill_read {
                return now(tool_error(
                    "TOOL_DISABLED",
                    JsStr::from("EO gave this run no skills to load."),
                ));
            }
            if single_string(args, "slug").is_none() {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from(
                        "skill_read takes `slug`, a skill's name as your prompt lists it, and nothing else.",
                    ),
                ));
            }
            return Ok(write_through_eo(self.bridge.as_ref(), SKILL_READ, args));
        }

        if let Some(tool) = SKILL_WRITE_TOOLS.iter().copied().find(|tool| is(tool)) {
            if !self.skill_tools.contains(&tool) {
                return now(tool_error(
                    "TOOL_NOT_SERVED",
                    skill_tool_not_served(&JsStr::from(tool)),
                ));
            }
            let schema = self
                .definition(tool)
                .and_then(|definition| definition.prop("inputSchema").cloned())
                .unwrap_or(Json::Null);
            if !fits_schema(args, &schema) {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    js![
                        tool,
                        " takes ",
                        &describe_args(&schema),
                        ", as strings except where it says otherwise, and nothing else."
                    ],
                ));
            }
            return Ok(write_through_eo(self.bridge.as_ref(), tool, args));
        }

        if let Some(tool) = MODULE_CHANGE_TOOLS.iter().copied().find(|tool| is(tool)) {
            if !self.listed.module_changes {
                return now(tool_error(
                    "TOOL_DISABLED",
                    js![
                        "This turn is not served ",
                        tool,
                        ": only the assistant's chat and a module's scenario chat prepare module changes."
                    ],
                ));
            }
            let Some(object) = valid_object(args) else {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    js![tool, " takes an object of the arguments it lists."],
                ));
            };
            let allowed: Vec<JsStr> = self
                .definition(tool)
                .and_then(|definition| {
                    definition
                        .prop("inputSchema")
                        .and_then(|schema| schema.prop("properties"))
                        .and_then(Json::as_obj)
                        .map(|properties| properties.keys().cloned().collect())
                })
                .unwrap_or_default();
            if !object.keys().all(|key| allowed.contains(key)) {
                let listed: Vec<JsStr> = allowed.iter().map(|key| js!["`", key, "`"]).collect();
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    js![
                        tool,
                        " takes ",
                        &JsStr::join(&listed, ", "),
                        ", and nothing else."
                    ],
                ));
            }
            return Ok(write_through_eo(self.bridge.as_ref(), tool, args));
        }

        if is(MEMORY_READ) {
            return Ok(Answer::Now(Ok(self.memory_read(args))));
        }

        if is(MEMORY_NOTE) {
            if !self.writable {
                return now(tool_error(
                    "TOOL_DISABLED",
                    JsStr::from("memory_note is not granted to this agent."),
                ));
            }
            if self.memory_scopes.is_empty() {
                return now(tool_error(
                    "TOOL_DISABLED",
                    JsStr::from("This run has no memory to write to."),
                ));
            }
            let Some(object) = valid_object(args)
                .filter(|object| object.has_only_keys(&["scope", "text", "replaces"]))
            else {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from(
                        "memory_note takes `scope` (\"project\", or a workspace or container id), `text` and, optionally, `replaces`, and nothing else.",
                    ),
                ));
            };
            if object
                .get("replaces")
                .is_some_and(|replaces| !is_string_array(replaces))
            {
                return now(tool_error(
                    "INVALID_ARGUMENT",
                    JsStr::from(
                        "`replaces` is a list of the ids of memory entries this note replaces.",
                    ),
                ));
            }
            return Ok(write_through_eo(self.bridge.as_ref(), MEMORY_NOTE, args));
        }

        if is("attachment_read") {
            return self
                .attachment_read(args)
                .map(|result| Answer::Now(Ok(result)));
        }

        now(tool_error(
            "TOOL_NOT_FOUND",
            js!["EO has no tool named \"", &json::to_js_string(name)?, "\"."],
        ))
    }

    fn comment_search(&self, args: &Json) -> Answer {
        let now = |result: Json| Answer::Now(Ok(result));
        let invalid = || {
            tool_error(
                "INVALID_ARGUMENT",
                JsStr::from("comment_search requires a ticket key and a pattern."),
            )
        };
        let Some(object) =
            valid_object(args).filter(|object| object.has_only_keys(&["key", "pattern"]))
        else {
            return now(invalid());
        };
        let (Some(Json::Str(key)), Some(Json::Str(pattern))) =
            (object.get("key"), object.get("pattern"))
        else {
            return now(invalid());
        };
        if key.trim().is_empty() || pattern.is_empty() {
            return now(invalid());
        }
        if pattern.len() > MAX_SEARCH_PATTERN {
            return now(tool_error(
                "INVALID_ARGUMENT",
                JsStr::from(format!(
                    "A search pattern may be at most {MAX_SEARCH_PATTERN} characters."
                )),
            ));
        }
        if let Err(error) = crate::regex::parse(pattern) {
            return now(tool_error(
                "INVALID_ARGUMENT",
                js![
                    "\"",
                    pattern,
                    "\" is not a valid regular expression: ",
                    &crate::regex::error_message(pattern, error)
                ],
            ));
        }
        let Some(db) = &self.db else {
            return now(tool_error(
                "DATABASE_UNAVAILABLE",
                JsStr::from("EO's comment store is unavailable."),
            ));
        };
        let input: SearchInput = match render::read_comment_search(db, key) {
            Err(_) => {
                return now(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO could not read the comment store."),
                ));
            }
            Ok(None) => {
                return now(text_result(js![
                    "No ticket with key \"",
                    key,
                    "\". Check the board listing for the keys that exist."
                ]));
            }
            Ok(Some(input)) => input,
        };
        let pattern = pattern.clone();
        Answer::Later(Box::new(move || {
            let offsets = crate::search::search_offsets(&pattern, &input.bodies);
            Ok(text_result(render::render_comment_search(
                &input,
                offsets.as_deref(),
            )))
        }))
    }

    /// `memoryRead`.
    fn memory_read(&self, args: &Json) -> Json {
        if self.memory_scopes.is_empty() {
            return tool_error(
                "TOOL_DISABLED",
                JsStr::from("No memory was delivered to this turn, so there is none to read."),
            );
        }
        let Some(object) =
            valid_object(args).filter(|object| object.has_only_keys(&["scope", "entryId"]))
        else {
            return tool_error(
                "INVALID_ARGUMENT",
                JsStr::from("memory_read takes `scope`, `entryId`, or neither, and nothing else."),
            );
        };
        let scope = object.get("scope");
        let entry = object.get("entryId");
        let blank = |value: Option<&Json>| {
            value.is_some_and(|value| !matches!(value, Json::Str(text) if !text.trim().is_empty()))
        };
        if blank(scope) || blank(entry) {
            return tool_error(
                "INVALID_ARGUMENT",
                JsStr::from("`scope` and `entryId` are non-empty strings."),
            );
        }
        if scope.is_some() && entry.is_some() {
            return tool_error(
                "INVALID_ARGUMENT",
                JsStr::from(
                    "Give `scope` to list a scope, or `entryId` to read an entry — not both.",
                ),
            );
        }
        let Some(db) = &self.db else {
            return tool_error(
                "DATABASE_UNAVAILABLE",
                JsStr::from("EO's memory store is unavailable."),
            );
        };
        let unavailable = || {
            tool_error(
                "DATABASE_UNAVAILABLE",
                JsStr::from("EO could not read its memory store."),
            )
        };
        if let Some(Json::Str(entry_id)) = entry {
            let row = match db.one("SELECT id, scope_kind, scope_id, body, created_at, retired_at, retired_reason FROM memories WHERE id = ?", &[Param::Text(entry_id)]) {
                Ok(row) => row,
                Err(_) => return unavailable(),
            };
            let scope = row.as_ref().and_then(|row| {
                let (kind, id) = (row.get("scope_kind"), row.get("scope_id"));
                self.memory_scopes.iter().find(|candidate| {
                    kind.strict_eq(&Val::Str(candidate.kind.clone()))
                        && id.strict_eq(&Val::Str(candidate.id.clone()))
                })
            });
            let (Some(row), Some(scope)) = (row.as_ref(), scope) else {
                return tool_error(
                    "MEMORY_NOT_FOUND",
                    js![
                        "No memory entry you may read has the id \"",
                        entry_id,
                        "\"."
                    ],
                );
            };
            return render::render_memory_entry(row, scope)
                .map_or_else(|_| unavailable(), text_result);
        }
        if let Some(Json::Str(wanted)) = scope {
            let Some(scope) = self
                .memory_scopes
                .iter()
                .find(|candidate| candidate.id == *wanted)
            else {
                return tool_error(
                    "SCOPE_NOT_FOUND",
                    js![
                        "\"",
                        wanted,
                        "\" is not a scope you may read. Call memory_read with no arguments for the ones you may."
                    ],
                );
            };
            return render::render_memory_listing(db, scope)
                .map_or_else(|_| unavailable(), text_result);
        }
        render::render_memory_scopes(db, &self.memory_scopes)
            .map_or_else(|_| unavailable(), text_result)
    }

    /// `attachment_read`. A MIME type that is not a string is the original's TypeError, thrown
    /// out of the handler.
    fn attachment_read(&self, args: &Json) -> Result<Json, Thrown> {
        let Some(attachment_id) = single_string(args, "attachmentId") else {
            return Ok(tool_error(
                "INVALID_ARGUMENT",
                JsStr::from("attachment_read requires exactly one non-empty attachment ID."),
            ));
        };
        let Some(db) = &self.db else {
            return Ok(tool_error(
                "DATABASE_UNAVAILABLE",
                JsStr::from("EO's attachment store is unavailable."),
            ));
        };
        let attachment = match db.one(
            "SELECT id, storage_path, mime_type, size FROM attachments WHERE id = ?",
            &[Param::Text(attachment_id)],
        ) {
            Ok(attachment) => attachment,
            Err(_) => {
                return Ok(tool_error(
                    "DATABASE_UNAVAILABLE",
                    JsStr::from("EO could not read the attachment store."),
                ));
            }
        };
        let Some(attachment) = attachment else {
            return Ok(tool_error(
                "ATTACHMENT_NOT_FOUND",
                js!["No attachment exists with ID \"", attachment_id, "\"."],
            ));
        };
        let Some(data) = read_path(&attachment.get("storage_path")) else {
            return Ok(tool_error(
                "ATTACHMENT_UNREADABLE",
                js![
                    "Attachment \"",
                    attachment_id,
                    "\" is not readable from durable storage."
                ],
            ));
        };
        let mut metadata = Obj::new();
        for (key, column) in [
            ("attachmentId", "id"),
            ("mimeType", "mime_type"),
            ("size", "size"),
        ] {
            if let Some(value) = val_json(&attachment.get(column)) {
                metadata.insert(key, value);
            }
        }
        let Val::Str(mime_type) = attachment.get("mime_type") else {
            return Err(Thrown(
                "attachment.mime_type.startsWith is not a function".to_string(),
            ));
        };
        if mime_type.starts_with_str("text/")
            || [
                "application/json",
                "application/xml",
                "application/javascript",
            ]
            .iter()
            .any(|kind| mime_type.eq_str(kind))
        {
            let text = JsStr::from(String::from_utf8_lossy(&data).as_ref());
            return Ok(obj![
                (
                    "content",
                    Json::Arr(vec![obj![
                        ("type", Json::str("text")),
                        ("text", Json::Str(text))
                    ]])
                ),
                ("structuredContent", Json::Obj(metadata))
            ]);
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(&data);
        if mime_type.starts_with_str("image/") {
            return Ok(obj![
                (
                    "content",
                    Json::Arr(vec![obj![
                        ("type", Json::str("image")),
                        ("data", Json::str(&encoded)),
                        ("mimeType", Json::Str(mime_type.clone()))
                    ]])
                ),
                ("structuredContent", Json::Obj(metadata)),
            ]);
        }
        let uri = js!["eo-attachment://", &attachment.str("id")];
        Ok(obj![
            (
                "content",
                Json::Arr(vec![obj![
                    ("type", Json::str("resource")),
                    (
                        "resource",
                        obj![
                            ("uri", Json::Str(uri)),
                            ("mimeType", Json::Str(mime_type.clone())),
                            ("blob", Json::str(&encoded))
                        ]
                    )
                ]])
            ),
            ("structuredContent", Json::Obj(metadata)),
        ])
    }
}
