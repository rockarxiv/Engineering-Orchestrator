//! Fetching the index's binary (`repositoryIntelligence/binary/install.ts`'s `installCodeWiki`
//! and `fetchChecksum`, `composition.ts`'s `ensureCodeWikiInstalled`, `binary/zip.ts`; A-08,
//! rust/W8.md LF-1): EO fetches it, it does not bundle it.
//!
//! The order is the security story and is the TypeScript's, which is the runtimes' order: read
//! the publisher's own digest (`<asset>.sha256` beside the release asset, as `sha256sum` writes
//! it), download, **verify before anything is written or made executable**, and only then
//! unpack — into a `.partial` sibling renamed into place at the end, so an install killed halfway
//! leaves nothing [`super::binary::resolve`] would mistake for a working binary. Requests go out
//! as the core's runtime manager sends them (`eo_core::core::runtimes::download::fetch`: Node's
//! `fetch`, HTTP/1.1, no proxy), and the archive is read by the one gunzip and tar reader the
//! core has, with its path check. Windows' `.zip` is expanded by the system's own bsdtar, by its
//! absolute path (EO-389).
//!
//! Every way it can fail is a sentence for a person, as the TypeScript words it: the reason the
//! index step writes onto its row and says in its comment, and that a press writes onto the row
//! before answering in EO's own words.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use eo_core::core::runtimes::download;
use eo_core::core::supervisor::side_call_slots::AbortSignal;
use sha2::Digest;

use super::binary::{self, LABEL, Resolved, VERSION};
use crate::workspace::git::{code_span, node_fs_message};

/// `CODEWIKI.repository`: GitHub Releases is the only place these builds exist.
const REPOSITORY: &str = "0xsyncroot/codewiki";

/// Where GitHub serves a release's assets.
const RELEASES: &str = "https://github.com";

thread_local! {
    /// The server the releases are fetched from in place of GitHub, on this thread: the seam
    /// the TypeScript's tests take with `fetchImpl`, for a test's local server.
    static RELEASES_AT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Fetches from `base` in place of `https://github.com` on this thread, or from GitHub again with
/// `None`.
pub fn pretend_releases(base: Option<&str>) {
    RELEASES_AT.with(|held| *held.borrow_mut() = base.map(str::to_owned));
}

/// `assetUrl(spec, asset)`: the pinned tag, never a moving one.
pub fn asset_url(asset: &str) -> String {
    let base = RELEASES_AT
        .with(|held| held.borrow().clone())
        .unwrap_or_else(|| RELEASES.to_owned());
    format!("{base}/{REPOSITORY}/releases/download/v{VERSION}/{asset}")
}

/// `checksumUrl(spec, asset)`.
pub fn checksum_url(asset: &str) -> String {
    format!("{}.sha256", asset_url(asset))
}

/// `parseChecksum(text)`: the first field, if it looks like a SHA-256, lowercased; never
/// "install it anyway".
pub fn parse_checksum(text: &str) -> Option<String> {
    let token = eo_core::ported::js_trim(text)
        .split(eo_core::ported::is_js_space)
        .next()
        .unwrap_or_default();
    (token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| token.to_ascii_lowercase())
}

/// `matchesSha256(bytes, expected)`.
fn matches_sha256(bytes: &[u8], expected: &str) -> bool {
    let digest = sha2::Sha256::digest(bytes);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    hex == expected.to_ascii_lowercase()
}

/// `fetchImpl(url, { signal })`: the status and body, or what the request threw.
async fn fetch(url: &str, signal: Option<&AbortSignal>) -> Result<(u16, Vec<u8>), String> {
    let aborted = "This operation was aborted".to_owned();
    if signal.is_some_and(AbortSignal::aborted) {
        return Err(aborted);
    }
    let stopped = async {
        match signal {
            Some(signal) => signal.aborted_future().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        fetched = download::fetch(url) => fetched,
        () = stopped => Err(aborted),
    }
}

fn ok_status(status: u16) -> bool {
    (200..300).contains(&status)
}

/// Why an install stopped: a sentence already said (`return { problem }`), or what was thrown,
/// which the `catch` words (`Installing … failed — …`).
enum Stopped {
    Said(String),
    Thrown(String),
    Unpacking(String),
}

fn fs<T>(result: std::io::Result<T>, syscall: &str, path: &Path) -> Result<T, Stopped> {
    result
        .map_err(|error| Stopped::Thrown(node_fs_message(&error, syscall, &path.to_string_lossy())))
}

/// `rmSync(path, { recursive: true, force: true })`.
fn remove(path: &Path) -> Result<(), Stopped> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return fs(Err(error), "lstat", path),
    };
    let removed = if metadata.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    match removed {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => fs(other, "rm", path),
    }
}

fn make_executable(path: &Path) -> Result<(), Stopped> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs(
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)),
            "chmod",
            path,
        )
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// `expandArchive(archive, destination)`: the system's bsdtar, by its absolute path, with an
/// argument array.
async fn expand_zip(archive: &Path, destination: &Path) -> Result<(), String> {
    let tar = eo_process::system_exe::windows_system_tar(None);
    let failed = |detail: &str| {
        format!(
            "{tar} could not expand {}: {}",
            archive.to_string_lossy(),
            eo_core::ported::js_trim(detail)
        )
    };
    let _ = std::fs::remove_dir_all(destination);
    std::fs::create_dir_all(destination).map_err(|error| {
        failed(&node_fs_message(
            &error,
            "mkdir",
            &destination.to_string_lossy(),
        ))
    })?;
    let mut command = tokio::process::Command::new(&tar);
    command
        .args(["-xf"])
        .arg(archive)
        .arg("-C")
        .arg(destination)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    eo_process::sys::hide_window(&mut command);
    let output = command.output().await.map_err(|error| {
        failed(&format!(
            "spawn {tar} {}",
            eo_process::sys::error_code(&error)
        ))
    })?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = if eo_core::ported::js_trim(&stderr).is_empty() {
        format!(
            "Command failed: {tar} -xf {} -C {}",
            archive.to_string_lossy(),
            destination.to_string_lossy()
        )
    } else {
        stderr.into_owned()
    };
    Err(failed(&detail))
}

/// `installCodeWiki({ root, fetchImpl, platform, arch, onProgress })`: the executable, or the
/// problem in a person's words.
pub async fn install_codewiki(
    root: &Path,
    platform: &str,
    arch: &str,
    signal: Option<&AbortSignal>,
    on_progress: &dyn Fn(usize, usize),
) -> Result<PathBuf, String> {
    // Before any network call: a platform upstream does not build for is an answer.
    let Some(asset) = binary::asset_for(platform, arch) else {
        return Err(binary::unsupported_reason(platform, arch));
    };
    let target = binary::install_directory(root);
    let partial = PathBuf::from(format!("{}.partial", target.to_string_lossy()));
    let staged = PathBuf::from(format!("{}.download", target.to_string_lossy()));
    let binary_name = binary::binary_name(platform);
    let attempt = async {
        // `fetchChecksum`.
        let (status, body) = fetch(&checksum_url(asset), signal)
            .await
            .map_err(Stopped::Thrown)?;
        if !ok_status(status) {
            return Err(Stopped::Thrown(format!(
                "the published checksum for {asset} answered HTTP {status}"
            )));
        }
        let Some(expected) = parse_checksum(&String::from_utf8_lossy(&body)) else {
            return Err(Stopped::Thrown(format!(
                "the published checksum for {asset} was not a SHA-256 digest, so the download cannot be verified"
            )));
        };
        let (status, bytes) = fetch(&asset_url(asset), signal)
            .await
            .map_err(Stopped::Thrown)?;
        if !ok_status(status) {
            return Err(Stopped::Said(format!(
                "Downloading {LABEL} failed: HTTP {status}."
            )));
        }
        on_progress(bytes.len(), bytes.len());
        if !matches_sha256(&bytes, &expected) {
            return Err(Stopped::Said(format!(
                "The {LABEL} download did not match the SHA-256 checksum published beside it, so EO discarded it. Nothing was installed. This is worth reporting."
            )));
        }
        // Nothing above this line has touched the disk.
        remove(&partial)?;
        remove(&staged)?;
        if asset.ends_with(".zip") {
            if let Some(parent) = staged.parent() {
                fs(std::fs::create_dir_all(parent), "mkdir", parent)?;
            }
            fs(std::fs::write(&staged, &bytes), "open", &staged)?;
            expand_zip(&staged, &partial)
                .await
                .map_err(Stopped::Unpacking)?;
            remove(&staged)?;
        } else {
            let tar =
                download::gunzip(&bytes).map_err(|error| Stopped::Thrown(error.0.to_owned()))?;
            for entry in download::extract_tar(&tar) {
                if !download::is_safe_entry_path(&entry.path) {
                    let _ = remove(&partial);
                    return Err(Stopped::Said(format!(
                        "The {LABEL} archive contained an unsafe path ({}); nothing was installed.",
                        code_span(&entry.path)
                    )));
                }
                let destination = partial.join(&entry.path);
                if let Some(parent) = destination.parent() {
                    fs(std::fs::create_dir_all(parent), "mkdir", parent)?;
                }
                fs(
                    std::fs::write(&destination, entry.contents),
                    "open",
                    &destination,
                )?;
                if entry.mode.is_some_and(|mode| mode & 0o111 != 0) {
                    make_executable(&destination)?;
                }
            }
        }
        // Upstream ships one file at the archive root; anything else fails loudly.
        let unpacked = partial.join(binary_name);
        if !unpacked.exists() {
            let _ = remove(&partial);
            return Err(Stopped::Said(format!(
                "The {LABEL} archive did not contain {binary_name}. EO will not guess at which file to run."
            )));
        }
        make_executable(&unpacked)?;
        remove(&target)?;
        if let Some(parent) = target.parent() {
            fs(std::fs::create_dir_all(parent), "mkdir", parent)?;
        }
        std::fs::rename(&partial, &target).map_err(|error| {
            // Node names both ends of a rename.
            Stopped::Thrown(format!(
                "{} -> '{}'",
                node_fs_message(&error, "rename", &partial.to_string_lossy()),
                target.to_string_lossy()
            ))
        })?;
        // Only now, with a complete current version in place.
        binary::prune_superseded_installs(root);
        Ok(target.join(binary_name))
    };
    match attempt.await {
        Ok(binary) => Ok(binary),
        Err(Stopped::Said(problem)) => Err(problem),
        Err(stopped) => {
            let _ = remove(&partial);
            let _ = remove(&staged);
            let reason = match stopped {
                Stopped::Unpacking(message) => {
                    format!("the archive could not be unpacked: {}", code_span(&message))
                }
                Stopped::Thrown(message) | Stopped::Said(message) => code_span(&message),
            };
            Err(format!("Installing {LABEL} failed — {reason}"))
        }
    }
}

/// `ensureInstalled()` (`ensureCodeWikiInstalled`): the binary EO's cache holds, fetched first
/// where it holds none, or why there is none. Narrated through `report` as the TypeScript
/// narrates it: a line before a download there is something to download for, the share
/// downloaded, and the install.
pub async fn ensure_installed(
    root: &Path,
    signal: Option<&AbortSignal>,
    report: &dyn Fn(&str),
) -> Result<Resolved, String> {
    if let executable @ Resolved::Cached(_) = binary::resolve(root) {
        // The second place a superseded copy is collected (EO-158).
        binary::prune_superseded_installs(root);
        return Ok(executable);
    }
    let (platform, arch) = binary::machine();
    if binary::asset_for(&platform, &arch).is_some() {
        report(&format!(
            "Downloading {LABEL} {VERSION}, which EO has not fetched on this machine yet."
        ));
    }
    // `PROGRESS_STEP`: ten lines at most, not one per chunk.
    let announced = std::cell::Cell::new(0.0_f64);
    let on_progress = |received: usize, total: usize| {
        if total == 0 {
            return;
        }
        #[expect(clippy::cast_precision_loss, reason = "a share of a download")]
        let fraction = received as f64 / total as f64;
        if fraction < announced.get() + 0.1 {
            return;
        }
        announced.set((fraction / 0.1).floor() * 0.1);
        report(&format!(
            "Downloaded {}% of {LABEL} {VERSION}.",
            eo_js::number_to_string((fraction * 100.0).round())
        ));
    };
    match install_codewiki(root, &platform, &arch, signal, &on_progress).await {
        Ok(binary) => {
            report(&format!("{LABEL} {VERSION} is installed."));
            Ok(Resolved::Cached(binary))
        }
        Err(problem) => Err(problem),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checksum_is_read_as_sha256sum_writes_it() {
        let digest = "A".repeat(64);
        assert_eq!(
            parse_checksum(&format!("  {digest}  codewiki.tar.gz\n")),
            Some("a".repeat(64))
        );
        assert_eq!(parse_checksum("abc  codewiki.tar.gz"), None);
        assert_eq!(parse_checksum(""), None);
        assert_eq!(parse_checksum(&"g".repeat(64)), None);
    }

    #[test]
    fn the_pinned_release_is_asked_for_by_its_tag() {
        assert_eq!(
            asset_url("codewiki-x86_64-unknown-linux-gnu.tar.gz"),
            "https://github.com/0xsyncroot/codewiki/releases/download/v0.2.1/codewiki-x86_64-unknown-linux-gnu.tar.gz"
        );
        assert_eq!(
            checksum_url("a.zip"),
            "https://github.com/0xsyncroot/codewiki/releases/download/v0.2.1/a.zip.sha256"
        );
    }
}
