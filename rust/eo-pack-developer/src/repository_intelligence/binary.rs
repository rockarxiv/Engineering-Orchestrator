//! The index's binary and its cache (`repositoryIntelligence/binary/catalog.ts`, `resolve.ts`,
//! `install.ts`'s paths and its prune; A-08: EO fetches, it does not bundle): which build EO knows
//! how to fetch for this machine, where the fetched one is cached, and whether it is there.
//!
//! Fetching it is [`super::install`]'s (rust/W8.md LF-1); running one is `codewiki/`'s (P3b).

use std::path::{Path, PathBuf};

use eo_core::core::runtimes::catalog::{node_arch, node_platform};

/// `CODEWIKI.label`.
pub const LABEL: &str = "CodeWiki";
/// `CODEWIKI.id`.
const ID: &str = "codewiki";
/// `CODEWIKI.version`: pinned, never `latest`.
pub const VERSION: &str = "0.2.1";

/// `CODEWIKI.assetFor(platform, arch)`: v0.2.1's release assets, or none where upstream ships
/// none.
pub fn asset_for(platform: &str, arch: &str) -> Option<&'static str> {
    match (platform, arch) {
        ("linux", "x64") => Some("codewiki-x86_64-unknown-linux-gnu.tar.gz"),
        ("linux", "arm64") => Some("codewiki-aarch64-unknown-linux-gnu.tar.gz"),
        ("darwin", "arm64") => Some("codewiki-aarch64-apple-darwin.tar.gz"),
        ("win32", "x64") => Some("codewiki-x86_64-pc-windows-msvc.zip"),
        _ => None,
    }
}

/// `CODEWIKI.binaryName(platform)`.
pub fn binary_name(platform: &str) -> &'static str {
    if platform == "win32" {
        "codewiki.exe"
    } else {
        "codewiki"
    }
}

/// `unsupportedReason(spec, platform, arch)`.
pub fn unsupported_reason(platform: &str, arch: &str) -> String {
    let machine = if platform == "darwin" && arch == "x64" {
        "Intel Macs".to_owned()
    } else {
        let name = match platform {
            "linux" => "Linux",
            "darwin" => "macOS",
            "win32" => "Windows",
            other => other,
        };
        format!("{name} {arch}")
    };
    format!(
        "{LABEL} {VERSION} publishes no build for {machine} ({platform} {arch}), so repository intelligence is unavailable on this machine."
    )
}

/// `repositoryIntelligenceRoot(userDataPath)`.
pub fn root_under(user_data: &Path) -> PathBuf {
    user_data.join("repositoryIntelligence")
}

/// `fallbackRepositoryIntelligenceRoot()`.
pub fn fallback_root() -> PathBuf {
    std::env::temp_dir().join("eo-repositoryIntelligence")
}

/// `installDirectory(root, spec)`.
pub fn install_directory(root: &Path) -> PathBuf {
    root.join(format!("{ID}@{VERSION}"))
}

/// `ResolvedCodeWiki` (`codeWikiExecutable`'s answer): the binary EO's cache holds at the pinned
/// version, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// `source: "cache"`.
    Cached(PathBuf),
    /// `source: "absent"`, with the sentence for a person, and whether a build exists for this
    /// machine at all.
    Absent { reason: String, supported: bool },
}

/// `isExecutable(path)`: executable by this process, or on Windows merely there.
fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // `access(X_OK)` for the file's owner, which is this process for EO's own cache.
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.exists()
    }
}

thread_local! {
    /// The machine [`resolve`] answers for in place of this one, on this thread: the seam a
    /// replay takes where the TypeScript's recording redefined `process.platform`.
    static MACHINE: std::cell::RefCell<Option<(String, String)>> =
        const { std::cell::RefCell::new(None) };
}

/// [`resolve`] told to answer for `platform` and `arch` on this thread, or for this machine
/// again with `None`.
pub fn pretend_machine(machine: Option<(&str, &str)>) {
    MACHINE.with(|held| {
        *held.borrow_mut() = machine.map(|(platform, arch)| (platform.to_owned(), arch.to_owned()));
    });
}

/// `process.platform` and `process.arch`, or what [`pretend_machine`] said on this thread.
pub fn machine() -> (String, String) {
    MACHINE
        .with(|held| held.borrow().clone())
        .unwrap_or_else(|| (node_platform().to_owned(), node_arch().to_owned()))
}

/// `resolveCodeWiki({ root })` on this machine: no configured path (nothing configures one).
pub fn resolve(root: &Path) -> Resolved {
    let (platform, arch) = machine();
    resolve_for(root, &platform, &arch)
}

/// [`resolve`] for a given platform and architecture.
pub fn resolve_for(root: &Path, platform: &str, arch: &str) -> Resolved {
    if asset_for(platform, arch).is_none() {
        return Resolved::Absent {
            reason: unsupported_reason(platform, arch),
            supported: false,
        };
    }
    let binary = install_directory(root).join(binary_name(platform));
    if is_executable(&binary) {
        return Resolved::Cached(binary);
    }
    Resolved::Absent {
        reason: format!("EO has not downloaded {LABEL} {VERSION} on this machine yet."),
        supported: true,
    }
}

/// `pruneSupersededInstalls(root)`: every other version's directory removed, the current one and
/// its in-progress siblings kept; what was removed, by name.
pub fn prune_superseded_installs(root: &Path) -> Vec<String> {
    let current = format!("{ID}@{VERSION}");
    let keep = [
        current.clone(),
        format!("{current}.partial"),
        format!("{current}.download"),
    ];
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    // `readdirSync`'s order.
    names.sort();
    let mut removed = Vec::new();
    for name in names {
        if !name.starts_with(&format!("{ID}@")) || keep.contains(&name) {
            continue;
        }
        let path = root.join(&name);
        let gone = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        if gone.is_ok() {
            removed.push(name);
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_upstream_publishes_nothing_for_says_so() {
        assert_eq!(
            unsupported_reason("darwin", "x64"),
            "CodeWiki 0.2.1 publishes no build for Intel Macs (darwin x64), so repository intelligence is unavailable on this machine."
        );
        assert_eq!(
            unsupported_reason("freebsd", "x64"),
            "CodeWiki 0.2.1 publishes no build for freebsd x64 (freebsd x64), so repository intelligence is unavailable on this machine."
        );
        assert_eq!(
            resolve_for(Path::new("/nowhere"), "linux", "x64"),
            Resolved::Absent {
                reason: "EO has not downloaded CodeWiki 0.2.1 on this machine yet.".into(),
                supported: true
            }
        );
    }
}
