//! PROTOCOL.md's `node`, said by the core itself (rust/W8.md R2): what the provider host is told
//! of the process it works for — the environment, the working directory and home, the Node a
//! module host runs on, the search PATH an agent's CLI is spawned with, and the `eo` server and
//! supervisor binaries chosen for this launch — as `providers/rustProvider.ts`'s `nodeContext()`
//! says it from the backend.
//!
//! The backend is spawned by the core with the core's own environment and working directory, so
//! what Node said was this process's own facts read from a child of it. The two binaries are
//! chosen as `startMain` chooses them (`rustMcpServerPath`, `rustMcpSupervisorPath`): an override
//! that exists, else the bundle's (`resources`, rust/W8.md N1), else the workspace's release build
//! found by walking up from where the backend's files are, and none under `EO_RUST=off`,
//! `EO_RUST_MCP=off` or `EO_RUST_OFF`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// `nodeContext()`: `server` is the `eo` server's script (`resources.eoMcpServer`), beside which
/// the supervisor's script is; `node` is the Node module hosts run on.
pub fn own_node_context(node: Option<&OsStr>, server: Option<&str>) -> Value {
    let env: Map<String, Value> = std::env::vars_os()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                Value::String(value.to_string_lossy().into_owned()),
            )
        })
        .collect();
    let read =
        |name: &str| std::env::var_os(name).map(|value| value.to_string_lossy().into_owned());
    let cwd = std::env::current_dir()
        .map(|cwd| cwd.to_string_lossy().into_owned())
        .unwrap_or_default();
    let home = std::env::home_dir()
        .map(|home| home.to_string_lossy().into_owned())
        .unwrap_or_default();
    let starts = search_starts(server);
    let binary = mcp_binary(&read, Binary::Server, &starts);
    let supervisor = match (mcp_binary(&read, Binary::Supervisor, &starts), server) {
        (Some(binary), Some(server)) => json!({
            "binary": binary,
            "script": Path::new(server)
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join("superviseStdioServer.mjs")
                .to_string_lossy(),
        }),
        _ => Value::Null,
    };
    json!({
        "env": env,
        "execPath": node.map_or_else(String::new, exec_path),
        "cwd": cwd,
        "home": home,
        "spawnPath": eo_process::search_path::agent_spawn_path(None),
        "eoBinary": binary,
        "supervisor": supervisor,
    })
}

/// The differences between what Node said and what the core says, by field (and by variable for
/// the environment): empty where they agree.
pub fn differences(node: &Value, own: &Value) -> Vec<String> {
    let mut differ = Vec::new();
    for key in [
        "execPath",
        "cwd",
        "home",
        "spawnPath",
        "eoBinary",
        "supervisor",
    ] {
        if node.get(key) != own.get(key) {
            differ.push(format!(
                "{key}: Node said {}, the core says {}",
                node.get(key).unwrap_or(&Value::Null),
                own.get(key).unwrap_or(&Value::Null)
            ));
        }
    }
    let empty = Map::new();
    let (theirs, ours) = (
        node["env"].as_object().unwrap_or(&empty),
        own["env"].as_object().unwrap_or(&empty),
    );
    let names: Vec<&String> = theirs
        .keys()
        .chain(ours.keys().filter(|name| !theirs.contains_key(*name)))
        .filter(|name| theirs.get(*name) != ours.get(*name))
        .collect();
    if !names.is_empty() {
        differ.push(format!(
            "env: {}",
            names
                .iter()
                .map(|name| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    differ
}

/// `process.execPath` of a Node started as `node`: its real path, found on `PATH` where it is a
/// bare name.
fn exec_path(node: &OsStr) -> String {
    let named = Path::new(node);
    let found = if named.components().count() > 1 || named.is_absolute() {
        Some(named.to_path_buf())
    } else {
        std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path)
                .map(|directory| directory.join(named))
                .find(|candidate| is_executable(candidate))
        })
    };
    found
        .and_then(|path| std::fs::canonicalize(path).ok())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[derive(Clone, Copy)]
enum Binary {
    Server,
    Supervisor,
}

/// Where the walk up for a workspace build starts: beside the backend's files, then beside this
/// binary.
fn search_starts(server: Option<&str>) -> Vec<PathBuf> {
    let mut starts = Vec::new();
    if let Some(directory) = server.and_then(|server| Path::new(server).parent()) {
        starts.push(directory.to_path_buf());
    }
    if let Some(directory) = std::env::current_exe()
        .ok()
        .and_then(|me| me.parent().map(Path::to_path_buf))
    {
        starts.push(directory);
    }
    starts
}

/// `rustMcpServerPath()` and `rustMcpSupervisorPath()`.
fn mcp_binary(
    read: &dyn Fn(&str) -> Option<String>,
    which: Binary,
    starts: &[PathBuf],
) -> Option<String> {
    let is = |name: &str, value: &str| read(name).as_deref() == Some(value);
    let (switch, unit, override_, crate_) = match which {
        Binary::Server => (
            "EO_RUST_MCP",
            "eo-mcp-server",
            "EO_MCP_SERVER_BINARY",
            "eo-mcp-server",
        ),
        Binary::Supervisor => (
            "EO_RUST_MCP_SUPERVISOR",
            "eo-mcp-supervisor",
            "EO_MCP_SUPERVISOR_BINARY",
            "eo-mcp-supervisor",
        ),
    };
    if is("EO_RUST", "off") || is("EO_RUST_MCP", "off") || is(switch, "off") {
        return None;
    }
    if read("EO_RUST_OFF")
        .unwrap_or_default()
        .split(',')
        .any(|name| name.trim() == unit)
    {
        return None;
    }
    // The supervisor is opt-in on Windows (`EO_RUST_MCP_SUPERVISOR=on`): no test there runs its
    // Windows half. The `eo` server is not: CI's Windows job runs its comparison with the binary
    // required (`EO_REQUIRE_RUST_MCP=1`), and a launch with no Node has no other `eo` server.
    if cfg!(windows) && matches!(which, Binary::Supervisor) && !is(switch, "on") {
        return None;
    }
    let binary = if cfg!(windows) {
        format!("{crate_}.exe")
    } else {
        crate_.to_owned()
    };
    if let Some(named) = read(override_).filter(|named| !named.is_empty()) {
        return Path::new(&named).exists().then_some(named);
    }
    // `app-resources/mcp-server/` and `app-resources/mcp-supervisor/` in a bundle (N1).
    if let Some(bundle) = crate::resources::bundle() {
        let packaged = match which {
            Binary::Server => bundle.mcp_server(),
            Binary::Supervisor => bundle.mcp_supervisor(),
        };
        if packaged.exists() {
            return Some(packaged.to_string_lossy().into_owned());
        }
    }
    for start in starts {
        let mut directory = start.clone();
        for _ in 0..8 {
            let built = directory
                .join("rust")
                .join(crate_)
                .join("target")
                .join("release")
                .join(&binary);
            if built.exists() {
                return Some(built.to_string_lossy().into_owned());
            }
            if !directory.pop() {
                break;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_binaries_are_off_where_rust_is_off_and_the_override_wins_where_it_exists() {
        let starts = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR"))];
        let off = |name: &str| (name == "EO_RUST").then(|| "off".to_owned());
        assert_eq!(mcp_binary(&off, Binary::Server, &starts), None);
        let listed =
            |name: &str| (name == "EO_RUST_OFF").then(|| "x, eo-mcp-supervisor".to_owned());
        assert_eq!(mcp_binary(&listed, Binary::Supervisor, &starts), None);
        let here = env!("CARGO_MANIFEST_DIR").to_owned();
        let named = move |name: &str| (name == "EO_MCP_SERVER_BINARY").then(|| here.clone());
        assert_eq!(
            mcp_binary(&named, Binary::Server, &starts).as_deref(),
            Some(env!("CARGO_MANIFEST_DIR"))
        );
        let missing =
            |name: &str| (name == "EO_MCP_SERVER_BINARY").then(|| "/no/such/eo".to_owned());
        assert_eq!(mcp_binary(&missing, Binary::Server, &starts), None);
    }

    #[test]
    fn differences_name_the_fields_and_variables_that_differ() {
        let node = json!({ "env": { "A": "1", "B": "2" }, "cwd": "/x", "home": "/h" });
        let own = json!({ "env": { "A": "1", "C": "3" }, "cwd": "/y", "home": "/h" });
        assert_eq!(
            differences(&node, &own),
            vec![
                "cwd: Node said \"/x\", the core says \"/y\"".to_owned(),
                "env: B, C".to_owned()
            ]
        );
        assert!(differences(&own, &own).is_empty());
    }
}
