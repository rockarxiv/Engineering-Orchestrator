//! Fetching an agent runtime (`runtimes/install.ts`, `runtimes/packages.ts`, `runtimes/tar.ts`)
//! and keeping it current (`reconcileManagedProvider`, `startManagedRuntimeReconciliation` and
//! `describeRuntime` in `ipc/runtimeCommands.ts`, A-08).
//!
//! The order is the security story and is the TypeScript's: read the registry's own integrity
//! hash for the pinned version, download, verify before anything is written or made executable,
//! and only then unpack — into a `.partial` sibling renamed into place at the end, so a download
//! killed halfway leaves nothing resolution would mistake for a runtime. Requests go out as
//! Node's `fetch` sends them (`client::Http`'s rules: HTTP/1.1, no proxy, redirects followed), and
//! a request that never reached the registry says `fetch failed`, as undici does.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};
use sha2::Digest;

use super::catalog::{CLAUDE_SDK, PackageSet, Runtime};
use super::inflate;
use super::status::{cache_prefixes, path_text, provider_of, read_dir_sorted};
use super::{Inner, Shared, Update};
use crate::ported::js;

/// `ResolvedRelease`.
struct Release {
    tarball: String,
    integrity: String,
    unpacked_bytes: Value,
}

/// An answer from the registry: its status and body, or why there was none (`fetch failed`).
async fn fetch(url: &str) -> Result<(u16, Vec<u8>), String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(300))
        .redirect(reqwest::redirect::Policy::limited(20))
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| "fetch failed".to_owned())?;
    let response = client
        .get(url)
        .header("accept", "*/*")
        .header("accept-language", "*")
        .header("sec-fetch-mode", "cors")
        .header("user-agent", "node")
        .send()
        .await
        .map_err(|_| "fetch failed".to_owned())?;
    let status = response.status().as_u16();
    let body = response
        .bytes()
        .await
        .map_err(|_| "terminated".to_owned())?;
    Ok((status, body.to_vec()))
}

fn ok_status(status: u16) -> bool {
    (200..300).contains(&status)
}

/// `packumentUrl(packageName)`: a scoped name's first slash encoded.
fn packument_url(registry: &str, package: &str) -> String {
    format!("{registry}/{}", package.replacen('/', "%2F", 1))
}

/// `resolveRelease(fetchImpl, packageName, version)`: what the registry says about one exact
/// version, or the error it threw.
async fn resolve_release(registry: &str, package: &str, version: &str) -> Result<Release, String> {
    let (status, body) = fetch(&packument_url(registry, package)).await?;
    if !ok_status(status) {
        return Err(format!("the npm registry answered {status} for {package}"));
    }
    let packument: Value = serde_json::from_slice(&body).map_err(|error| error.to_string())?;
    let dist = &packument["versions"][version]["dist"];
    let tarball = match &dist["tarball"] {
        Value::String(tarball) if !tarball.is_empty() => tarball.clone(),
        _ => return Err(format!("{package}@{version} is not published")),
    };
    let integrity = match &dist["integrity"] {
        Value::String(integrity) if !integrity.is_empty() => integrity.clone(),
        _ => {
            return Err(format!(
                "{package}@{version} publishes no integrity hash, so it cannot be verified"
            ));
        }
    };
    let unpacked_bytes = match &dist["unpackedSize"] {
        Value::Null => json!(0),
        other => other.clone(),
    };
    Ok(Release {
        tarball,
        integrity,
        unpacked_bytes,
    })
}

/// `matchesIntegrity(bytes, integrity)`: `sha512-…`, `sha384-…` or `sha256-…`, base64.
fn matches_integrity(bytes: &[u8], integrity: &str) -> bool {
    // `integrity.split("-", 2)`: the text before the first dash, and the text between it and
    // the second.
    let mut parts = integrity.split('-');
    let (Some(algorithm), Some(expected)) = (parts.next(), parts.next()) else {
        return false;
    };
    if algorithm.is_empty() || expected.is_empty() {
        return false;
    }
    let digest = match algorithm {
        "sha512" => sha2::Sha512::digest(bytes).to_vec(),
        "sha384" => sha2::Sha384::digest(bytes).to_vec(),
        "sha256" => sha2::Sha256::digest(bytes).to_vec(),
        _ => return false,
    };
    base64::engine::general_purpose::STANDARD.encode(digest) == expected
}

/// `TarEntry`.
pub(crate) struct TarEntry<'a> {
    pub path: String,
    pub contents: &'a [u8],
    pub mode: Option<i64>,
}

/// `readString(header, start, length)`: up to the first NUL, as UTF-8.
fn read_string(header: &[u8], start: usize, length: usize) -> String {
    let raw = &header[start..start + length];
    let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

/// `readOctal(header, start, length)`: `parseInt(text, 8)`, `None` for `NaN`.
fn read_octal(header: &[u8], start: usize, length: usize) -> Option<i64> {
    let text = read_string(header, start, length);
    let text = crate::ported::js_trim(&text);
    if text.is_empty() {
        return Some(0);
    }
    let (sign, digits) = match text.as_bytes()[0] {
        b'-' => (-1, &text[1..]),
        b'+' => (1, &text[1..]),
        _ => (1, text),
    };
    let leading: String = digits
        .chars()
        .take_while(|c| ('0'..='7').contains(c))
        .collect();
    if leading.is_empty() {
        return None;
    }
    i64::from_str_radix(&leading, 8)
        .ok()
        .map(|value| sign * value)
}

/// `extractTar(tar)`: every regular file, npm's `package/` stripped.
pub(crate) fn extract_tar(tar: &[u8]) -> Vec<TarEntry<'_>> {
    const BLOCK: usize = 512;
    let mut entries = Vec::new();
    let mut offset = 0_usize;
    while offset + BLOCK <= tar.len() {
        let header = &tar[offset..offset + BLOCK];
        if header[0] == 0 {
            break;
        }
        let name = read_string(header, 0, 100);
        let size = read_octal(header, 124, 12);
        let mode = read_octal(header, 100, 8);
        let kind = read_string(header, 156, 1);
        let prefix = read_string(header, 345, 155);
        let full = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        offset += BLOCK;
        let length = size
            .and_then(|size| usize::try_from(size).ok())
            .unwrap_or(0);
        if kind == "0" || kind.is_empty() {
            let end = offset.saturating_add(length).min(tar.len());
            entries.push(TarEntry {
                path: full.strip_prefix("package/").unwrap_or(&full).to_owned(),
                contents: &tar[offset.min(tar.len())..end],
                mode,
            });
        }
        match size {
            // `offset += NaN`: nothing more is read.
            None => break,
            Some(size) if size > 0 => {
                offset = offset.saturating_add(length.div_ceil(BLOCK) * BLOCK)
            }
            Some(_) => {}
        }
    }
    entries
}

/// `isSafeEntryPath(path)`, the gated port (rust/desktop-runtimes-rs).
fn is_safe_entry_path(path: &str) -> bool {
    desktop_runtimes_rs::port::is_safe_entry_path(path.to_owned()).unwrap_or(false)
}

/// libuv's words for an errno, as Node puts them in an `fs` error's message.
fn uv_description(code: &str) -> &'static str {
    match code {
        "ENOENT" => "no such file or directory",
        "EACCES" => "permission denied",
        "EPERM" => "operation not permitted",
        "EEXIST" => "file already exists",
        "ENOTDIR" => "not a directory",
        "EISDIR" => "illegal operation on a directory",
        "ENOTEMPTY" => "directory not empty",
        "ENOSPC" => "no space left on device",
        "EROFS" => "read-only file system",
        "EBUSY" => "resource busy or locked",
        "EXDEV" => "cross-device link not permitted",
        "EMFILE" => "too many open files",
        "EIO" => "i/o error",
        _ => "unknown error",
    }
}

/// An `fs` call's error as Node words it: `EACCES: permission denied, open '/x'`.
pub(crate) fn node_fs_error(error: &std::io::Error, syscall: &str, path: &Path) -> String {
    let code = eo_process::sys::error_code(error);
    format!(
        "{code}: {}, {syscall} '{}'",
        uv_description(&code),
        path_text(path)
    )
}

/// `rmSync(path, { recursive: true, force: true })`: gone, and nothing said if it never was.
pub(crate) fn remove_all(path: &Path) -> Result<(), String> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(node_fs_error(&error, "lstat", path)),
    };
    let removed = if metadata.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    match removed {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(node_fs_error(&error, "rm", path)),
    }
}

fn make_dirs(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|error| node_fs_error(&error, "mkdir", path))
}

fn write_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    std::fs::write(path, contents).map_err(|error| node_fs_error(&error, "open", path))
}

/// `chmodSync(path, 0o755)`.
fn make_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| node_fs_error(&error, "chmod", path))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn executable_bits(mode: Option<i64>) -> bool {
    mode.is_some_and(|mode| mode & 0o111 != 0)
}

fn rename(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::rename(from, to).map_err(|error| {
        let code = eo_process::sys::error_code(&error);
        format!(
            "{code}: {}, rename '{}' -> '{}'",
            uv_description(&code),
            path_text(from),
            path_text(to)
        )
    })
}

/// A path's parent, as `dirname` answers it.
fn parent(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// The `.partial` sibling a tree is assembled in.
fn partial_of(target: &Path) -> PathBuf {
    let mut text = target.as_os_str().to_owned();
    text.push(".partial");
    PathBuf::from(text)
}

/// What an install step ended with: done, or the problem the TypeScript returns (`Err`), with
/// `thrown` for one its `catch` turns into `Installing … failed — <reason>`.
enum Failed {
    Said(String),
    Thrown(String),
}

impl From<String> for Failed {
    fn from(message: String) -> Self {
        Self::Thrown(message)
    }
}

impl Inner {
    /// `installRuntime({ spec, root, fetchImpl })`: `Ok` once the executable is in place, or the
    /// problem.
    async fn install_runtime(&self, runtime: Runtime, announce: &Cell<bool>) -> Result<(), String> {
        let label = runtime.label();
        let (Some(package), Some(version)) = (
            runtime.package_for(self.platform, self.arch),
            runtime.version_for(self.platform, self.arch),
        ) else {
            return Err(format!(
                "{label} does not publish a build for {} {}.",
                self.platform, self.arch
            ));
        };
        let target = super::catalog::install_directory(&self.root(), runtime, &version);
        let partial = partial_of(&target);
        // From the first request on, the TypeScript's caller had awaited, and what it announced
        // reached the windows.
        announce.set(true);
        let outcome: Result<(), Failed> = async {
            let release = resolve_release(&self.deps.registry, &package, &version).await?;
            let (status, bytes) = fetch(&release.tarball).await?;
            if !ok_status(status) {
                return Err(Failed::Said(format!(
                    "Downloading {label} failed: HTTP {status}."
                )));
            }
            // Before anything touches the disk.
            if !matches_integrity(&bytes, &release.integrity) {
                return Err(Failed::Said(format!(
                    "The {label} download did not match the checksum the npm registry published for it, so EO discarded it. Nothing was installed. This is worth reporting."
                )));
            }
            remove_all(&partial)?;
            let binary = runtime.binary_name(self.platform);
            let mut found = false;
            let tar = inflate::gunzip(&bytes).map_err(|error| error.0.to_owned())?;
            for entry in extract_tar(&tar) {
                if !is_safe_entry_path(&entry.path) {
                    let _ = remove_all(&partial);
                    return Err(Failed::Said(format!(
                        "The {label} archive contained an unsafe path ({}); nothing was installed.",
                        entry.path
                    )));
                }
                let destination = partial.join(&entry.path);
                make_dirs(&parent(&destination))?;
                write_file(&destination, entry.contents)?;
                if executable_bits(entry.mode) {
                    make_executable(&destination)?;
                }
                if entry.path.ends_with(&format!("/{binary}")) || entry.path == binary {
                    found = true;
                    make_executable(&destination)?;
                }
            }
            if !found {
                let _ = remove_all(&partial);
                return Err(Failed::Said(format!(
                    "The {label} package did not contain {binary}. EO will not guess at which file to run."
                )));
            }
            remove_all(&target)?;
            make_dirs(&parent(&target))?;
            rename(&partial, &target)?;
            Ok(())
        }
        .await;
        match outcome {
            Ok(()) => Ok(()),
            Err(Failed::Said(problem)) => Err(problem),
            Err(Failed::Thrown(reason)) => {
                let _ = remove_all(&partial);
                Err(format!("Installing {label} failed — {reason}"))
            }
        }
    }

    /// `installPackageSet({ spec: CLAUDE_SDK, root, fetchImpl })`.
    async fn install_package_set(
        &self,
        set: &PackageSet,
        announce: &Cell<bool>,
    ) -> Result<(), String> {
        let target = set.directory(&self.root());
        let partial = partial_of(&target);
        let _ = remove_all(&partial);
        announce.set(true);
        let outcome: Result<(), Failed> = async {
            for pin in set.packages {
                let release = resolve_release(&self.deps.registry, pin.name, pin.version).await?;
                let (status, bytes) = fetch(&release.tarball).await?;
                if !ok_status(status) {
                    let _ = remove_all(&partial);
                    return Err(Failed::Said(format!(
                        "Downloading {} failed: HTTP {status}.",
                        pin.name
                    )));
                }
                if !matches_integrity(&bytes, &release.integrity) {
                    let _ = remove_all(&partial);
                    return Err(Failed::Said(format!(
                        "{}@{} did not match the checksum the npm registry published for it, so EO discarded it. Nothing was installed. This is worth reporting.",
                        pin.name, pin.version
                    )));
                }
                let package_root = partial.join("node_modules").join(pin.name);
                let tar = inflate::gunzip(&bytes).map_err(|error| error.0.to_owned())?;
                for file in extract_tar(&tar) {
                    if !is_safe_entry_path(&file.path) {
                        let _ = remove_all(&partial);
                        return Err(Failed::Said(format!(
                            "The {} archive contained an unsafe path ({}); nothing was installed.",
                            pin.name, file.path
                        )));
                    }
                    let destination = package_root.join(&file.path);
                    make_dirs(&parent(&destination))?;
                    write_file(&destination, file.contents)?;
                    if executable_bits(file.mode) {
                        make_executable(&destination)?;
                    }
                }
            }
            if !set.entry_in(&partial).exists() {
                let _ = remove_all(&partial);
                return Err(Failed::Said(format!(
                    "{} did not contain {}. Nothing was installed.",
                    set.label,
                    set.entry.join(std::path::MAIN_SEPARATOR_STR)
                )));
            }
            remove_all(&target)?;
            make_dirs(&parent(&target))?;
            rename(&partial, &target)?;
            Ok(())
        }
        .await;
        match outcome {
            Ok(()) => Ok(()),
            Err(Failed::Said(problem)) => Err(problem),
            Err(Failed::Thrown(reason)) => {
                let _ = remove_all(&partial);
                Err(format!("Installing {} failed — {reason}", set.label))
            }
        }
    }

    /// `cleanupSuperseded`: every directory of this provider's that is not the pinned one.
    fn cleanup_superseded(&self, runtime: Runtime) -> Result<(), String> {
        let mut active = Vec::new();
        if let Some(version) = runtime.version_for(self.platform, self.arch) {
            active.push(format!("{}@{version}", runtime.id()));
        }
        if runtime == Runtime::Claude {
            active.push(format!("{}@{}", CLAUDE_SDK.id, CLAUDE_SDK.version));
        }
        let root = self.root();
        let Ok(entries) = read_dir_sorted(&root) else {
            return Ok(());
        };
        let prefixes = cache_prefixes(runtime);
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !prefixes.iter().any(|prefix| name.starts_with(prefix)) || active.contains(&name) {
                continue;
            }
            remove_all(&root.join(entry.file_name()))?;
        }
        Ok(())
    }

    /// `managedProviderReady({ root, db }, provider)`, with no executable of an agent's own.
    fn managed_provider_ready(&self, runtime: Runtime) -> Result<bool, String> {
        let enabled = js::truthy(&self.managed_enabled(runtime)?);
        let cli = self.resolve(runtime, None, enabled);
        if cli.source != "cache" && cli.source != "configured" {
            return Ok(false);
        }
        Ok(runtime != Runtime::Claude || CLAUDE_SDK.resolve(&self.root()).is_some())
    }

    /// `reconcileManagedProvider`: one at a time per provider, joined by whoever asks meanwhile.
    /// The start is announced at once, as the TypeScript's synchronous first half announces it;
    /// `quietly` (the launch's) announces nothing until the first request leaves, since what the
    /// TypeScript said before its first await reached nobody (see
    /// [`Inner::reconcile_at_launch`]).
    pub(crate) fn reconcile(
        &self,
        runtime: Runtime,
        quietly: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value>>> {
        let (answer, answered) = tokio::sync::oneshot::channel();
        let joined = self.in_flight.borrow().get(&runtime).cloned();
        if let Some(shared) = joined {
            shared.waiting.borrow_mut().push(answer);
            return Box::pin(async move { answered.await.unwrap_or(Value::Null) });
        }
        let shared = Rc::new(Shared {
            waiting: std::cell::RefCell::new(vec![answer]),
        });
        self.in_flight
            .borrow_mut()
            .insert(runtime, Rc::clone(&shared));
        self.updates.borrow_mut().insert(
            runtime,
            Update {
                state: "updating",
                problem: None,
            },
        );
        let announce = Rc::new(Cell::new(!quietly));
        if announce.get() {
            self.changed(runtime);
        }
        let (Some(inner), Some(core)) = (self.me(), self.core.upgrade()) else {
            return Box::pin(async { Value::Null });
        };
        tokio::task::spawn_local(async move {
            let busy = core.busy();
            let answer = inner.reconcile_now(runtime, &announce).await;
            inner.in_flight.borrow_mut().remove(&runtime);
            for waiting in shared.waiting.borrow_mut().drain(..) {
                let _ = waiting.send(answer.clone());
            }
            drop(busy);
        });
        Box::pin(async move { answered.await.unwrap_or(Value::Null) })
    }

    /// The asynchronous half of `reconcileManagedProvider`.
    async fn reconcile_now(&self, runtime: Runtime, announce: &Cell<bool>) -> Value {
        let label = runtime.label();
        let changed = || {
            if announce.get() {
                self.changed(runtime);
            }
        };
        let result: Result<Value, String> = async {
            let installed: Result<(), String> = async {
                let resolved = self.resolve(runtime, None, true);
                if resolved.source != "cache" && resolved.source != "configured" {
                    self.install_runtime(runtime, announce).await?;
                }
                if runtime == Runtime::Claude && CLAUDE_SDK.resolve(&self.root()).is_none() {
                    self.install_package_set(&CLAUDE_SDK, announce).await?;
                }
                Ok(())
            }
            .await;
            // Whatever just happened, the binary EO would ask is not the one the cached answer
            // was about.
            if announce.get() {
                self.invalidate_and_announce(Some(runtime));
            } else {
                self.auth.invalidate(Some(runtime));
            }
            installed?;
            if !self.complete(runtime) {
                return Err(format!("{label} is still incomplete after installation."));
            }
            self.cleanup_superseded(runtime)?;
            self.updates.borrow_mut().remove(&runtime);
            let status = self.runtime_of(runtime)?;
            changed();
            Ok(json!({ "ok": true, "runtime": status, "problem": null }))
        }
        .await;
        match result {
            Ok(answer) => answer,
            Err(problem) => {
                self.updates.borrow_mut().insert(
                    runtime,
                    Update {
                        state: "error",
                        problem: Some(problem.clone()),
                    },
                );
                changed();
                json!({ "ok": false, "runtime": self.runtime_of(runtime).unwrap_or(Value::Null), "problem": problem })
            }
        }
    }

    /// `startManagedRuntimeReconciliation`: at launch, once, Codex then Claude, each brought to
    /// its pinned version where the person consented or a complete copy is there to tidy.
    ///
    /// Nothing it does before its first request is announced. The TypeScript did that part inside
    /// `startMain`'s synchronous start, before any window or the link's push relay could hear a
    /// push, so it reached nobody — all of it, for a copy already current, which needs no request;
    /// asked over the link, this runs a moment after that start returns, where the same
    /// announcements would reach every window. What follows a download is announced as the
    /// TypeScript's was, after its awaits.
    pub(crate) fn reconcile_at_launch(&self) {
        if self.reconciled.replace(true) {
            return;
        }
        for runtime in [Runtime::Codex, Runtime::Claude] {
            let consent = self
                .automatic_updates(runtime)
                .map(|value| js::truthy(&value));
            let ready = self.managed_provider_ready(runtime);
            match (consent, ready) {
                (Ok(false), Ok(false)) => continue,
                (Err(error), _) | (_, Err(error)) => {
                    eprintln!(
                        "[eo] reconciling {} at launch failed: {error}",
                        runtime.id()
                    );
                    continue;
                }
                _ => {}
            }
            drop(self.reconcile(runtime, true));
        }
    }

    /// `runtime:install`: consent, then the reconciliation; `config:changed` when it worked.
    pub(crate) async fn install_command(&self, args: &Value) -> Result<Value, String> {
        let provider = args["provider"].as_str().unwrap_or_default();
        let Some(runtime) = provider_of(provider) else {
            return Ok(
                json!({ "ok": false, "runtime": null, "problem": format!("{provider} has no managed runtime.") }),
            );
        };
        self.set_consent(runtime, true)?;
        let answer = self.reconcile(runtime, false).await;
        if answer["ok"] == true {
            self.deps.writer.push("config:changed", json!({}));
        }
        Ok(answer)
    }

    /// `runtime:setAutomaticUpdates`.
    pub(crate) async fn set_automatic_updates(&self, args: &Value) -> Result<Value, String> {
        let runtime = provider_of(args["provider"].as_str().unwrap_or_default())
            .ok_or("not a managed provider")?;
        let enabled = args["enabled"].as_bool().unwrap_or(false);
        self.set_consent(runtime, enabled)?;
        if !enabled {
            return Ok(
                json!({ "ok": true, "runtime": self.runtime_of(runtime)?, "problem": null }),
            );
        }
        Ok(self.reconcile(runtime, false).await)
    }

    /// `runtime:describe`: what would be fetched, asked of the registry.
    pub(crate) async fn describe(&self, args: &Value) -> Result<Value, String> {
        let provider = args["provider"].as_str().unwrap_or_default();
        if provider == CLAUDE_SDK.id {
            return Ok(self.describe_package_set().await);
        }
        let Some(runtime) = Runtime::of(provider) else {
            return Ok(
                json!({ "packageName": null, "packageVersion": null, "unpackedBytes": 0, "sourceUrl": null, "problem": null }),
            );
        };
        let (Some(package), Some(version)) = (
            runtime.package_for(self.platform, self.arch),
            runtime.version_for(self.platform, self.arch),
        ) else {
            return Ok(json!({
                "packageName": null,
                "packageVersion": null,
                "unpackedBytes": 0,
                "sourceUrl": null,
                "problem": format!(
                    "{} does not publish a build for {} {}. Set an executable path by hand if you have one.",
                    runtime.label(), self.platform, self.arch
                ),
            }));
        };
        let described: Result<Value, String> = async {
            let release = resolve_release(&self.deps.registry, &package, &version).await?;
            let mut unpacked = js::to_number(&release.unpacked_bytes);
            if runtime == Runtime::Claude {
                for pin in CLAUDE_SDK.packages {
                    let release =
                        resolve_release(&self.deps.registry, pin.name, pin.version).await?;
                    unpacked += js::to_number(&release.unpacked_bytes);
                }
            }
            Ok(json!({ "packageName": package, "packageVersion": version, "unpackedBytes": js::number(unpacked), "sourceUrl": release.tarball, "problem": null }))
        }
        .await;
        Ok(described.unwrap_or_else(|message| {
            json!({ "packageName": package, "packageVersion": version, "unpackedBytes": 0, "sourceUrl": null, "problem": format!("EO could not reach the npm registry: {message}") })
        }))
    }

    /// `describePackageSet`: the whole set's size, summed.
    async fn describe_package_set(&self) -> Value {
        let primary = CLAUDE_SDK.packages[0];
        let described: Result<Value, String> = async {
            let mut unpacked = 0.0;
            let mut source = None;
            for (index, pin) in CLAUDE_SDK.packages.iter().enumerate() {
                let release = resolve_release(&self.deps.registry, pin.name, pin.version).await?;
                unpacked += js::to_number(&release.unpacked_bytes);
                if index == 0 {
                    source = Some(release.tarball);
                }
            }
            Ok(json!({ "packageName": primary.name, "packageVersion": CLAUDE_SDK.version, "unpackedBytes": js::number(unpacked), "sourceUrl": source, "problem": null }))
        }
        .await;
        described.unwrap_or_else(|message| {
            json!({ "packageName": primary.name, "packageVersion": CLAUDE_SDK.version, "unpackedBytes": 0, "sourceUrl": null, "problem": format!("EO could not reach the npm registry: {message}") })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(name: &str, size: usize, mode: &str, kind: u8) -> Vec<u8> {
        let mut block = vec![0_u8; 512];
        block[..name.len()].copy_from_slice(name.as_bytes());
        block[100..100 + mode.len()].copy_from_slice(mode.as_bytes());
        let size = format!("{size:011o}");
        block[124..124 + size.len()].copy_from_slice(size.as_bytes());
        block[156] = kind;
        block
    }

    #[test]
    fn a_tarball_s_regular_files_without_npm_s_folder() {
        let mut tar = header("package/bin/codex", 3, "0000755", b'0');
        tar.extend(b"abc");
        tar.resize(1024, 0);
        tar.extend(header("package/vendor", 0, "0000755", b'5'));
        tar.extend(header("package/README", 2, "0000644", 0));
        tar.extend(b"hi");
        tar.resize(2560, 0);
        tar.extend([0_u8; 1024]);
        let entries = extract_tar(&tar);
        let seen: Vec<(&str, &[u8], Option<i64>)> = entries
            .iter()
            .map(|entry| (entry.path.as_str(), entry.contents, entry.mode))
            .collect();
        assert_eq!(
            seen,
            [
                ("bin/codex", &b"abc"[..], Some(0o755)),
                ("README", &b"hi"[..], Some(0o644))
            ]
        );
    }

    #[test]
    fn integrity_is_the_registry_s_hash() {
        let sha512 = base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(b"x"));
        assert!(matches_integrity(b"x", &format!("sha512-{sha512}")));
        assert!(!matches_integrity(b"y", &format!("sha512-{sha512}")));
        assert!(!matches_integrity(b"x", &format!("md5-{sha512}")));
        assert!(!matches_integrity(b"x", "sha512"));
    }

    #[test]
    fn a_scoped_name_has_its_slash_encoded() {
        assert_eq!(
            packument_url(super::super::REGISTRY, "@openai/codex"),
            "https://registry.npmjs.org/@openai%2Fcodex"
        );
    }

    #[test]
    fn octal_is_parse_int_s() {
        let mut block = vec![0_u8; 512];
        block[100..108].copy_from_slice(b" 755 \0\0\0");
        assert_eq!(read_octal(&block, 100, 8), Some(0o755));
        block[100..108].copy_from_slice(b"9\0\0\0\0\0\0\0");
        assert_eq!(read_octal(&block, 100, 8), None);
        block[100..108].copy_from_slice(b"\0\0\0\0\0\0\0\0");
        assert_eq!(read_octal(&block, 100, 8), Some(0));
    }
}
