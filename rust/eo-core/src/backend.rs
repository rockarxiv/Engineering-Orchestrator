//! Which `node` runs EO's TypeScript backend, and which script: the command the shell spawns
//! (`eo_shell::backend`), and beside which the core finds the module host (`core::host`).

use std::ffi::OsString;
use std::path::PathBuf;

/// Which `node` runs which script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendCommand {
    pub node: OsString,
    pub entry: PathBuf,
}

/// The backend this shell runs: `EO_SHELL_NODE` or `node` from `PATH`, and `EO_SHELL_BACKEND`
/// or the development build at `apps/desktop/out/shell/index.js`.
pub fn backend_command(env: &dyn Fn(&str) -> Option<OsString>) -> BackendCommand {
    let non_empty = |name: &str| env(name).filter(|value| !value.is_empty());
    BackendCommand {
        node: non_empty("EO_SHELL_NODE").unwrap_or_else(|| "node".into()),
        entry: non_empty("EO_SHELL_BACKEND")
            .map(PathBuf::from)
            .unwrap_or_else(development_entry),
    }
}

/// `apps/desktop/out/shell/index.js`, found from this crate's own directory.
pub fn development_entry() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/out/shell/index.js")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backend_is_node_on_the_development_build_unless_told_otherwise() {
        let command = backend_command(&|_| None);
        assert_eq!(command.node, OsString::from("node"));
        assert!(command.entry.ends_with("desktop/out/shell/index.js"));

        let command = backend_command(&|name| match name {
            "EO_SHELL_NODE" => Some("/opt/node/bin/node".into()),
            "EO_SHELL_BACKEND" => Some("/tmp/backend.mjs".into()),
            _ => None,
        });
        assert_eq!(
            command,
            BackendCommand {
                node: "/opt/node/bin/node".into(),
                entry: "/tmp/backend.mjs".into()
            }
        );

        let command = backend_command(&|_| Some(OsString::new()));
        assert_eq!(command.node, OsString::from("node"));
    }
}
