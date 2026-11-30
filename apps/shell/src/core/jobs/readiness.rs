//! Whether a module could run here, now (EO-816), and the environment it runs with:
//! `resolveModuleRun` (`modules/readiness.ts`) over `environmentFor` (`modules/secrets.ts`) and
//! the organisation's values (`policy/organisationSecrets.ts`), in the one scope a job's check
//! and an entry check read — the shared values, no step's own.
//!
//! The files are the backend's, read as `ported/secrets.rs` reads them for the settings screen:
//! `<userData>/module-secrets/secret-<NAME>.bin` (os_crypt), `reference-<NAME>.json`
//! (`{"variable": …}`, resolved against EO's own environment) and `variable-<NAME>.json`
//! (`{"value": …}`, a plain value, not redacted); and `<userData>/organisation-secrets/
//! secret-<NAME>.bin`, which wins over both.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::ported::secrets::OsCrypt;

/// `ModuleEnvironmentReadiness.status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvStatus {
    Set,
    Unset,
    Unreadable,
    Dangling(String),
}

/// `ModuleReadiness`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Readiness {
    /// Each `needs.bin` entry, and whether it was found.
    pub bin: Vec<(String, bool)>,
    pub env: Vec<(String, EnvStatus)>,
}

/// `ResolvedModuleRun`.
#[derive(Debug, Clone, Default)]
pub struct ResolvedRun {
    pub readiness: Readiness,
    pub env: Map<String, Value>,
    pub variables: Vec<String>,
}

/// Where a run's declared environment is read from.
pub struct SecretFiles {
    pub user_data: PathBuf,
    pub crypt: OsCrypt,
}

/// What one name holds in one store.
enum Read {
    Value(String),
    Plain(String),
    Absent,
    Unreadable,
    Dangling(String),
}

/// `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn is_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_missing(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

/// `JSON.parse(text)[field]`, of a file read as UTF-8.
fn json_field(bytes: &[u8], field: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(&String::from_utf8_lossy(bytes)).ok()? {
        Value::Object(mut fields) => fields.remove(field),
        _ => None,
    }
}

impl SecretFiles {
    fn file(
        &self,
        directory: &str,
        prefix: &str,
        name: &str,
        suffix: &str,
        what: &str,
    ) -> Result<PathBuf, String> {
        if !is_name(name) {
            return Err(format!(
                "refusing to build a {what} path from {}",
                Value::String(name.to_owned())
            ));
        }
        Ok(self
            .user_data
            .join(directory)
            .join(format!("{prefix}{name}{suffix}")))
    }

    fn decrypted(&self, path: &Path) -> Read {
        match std::fs::read(path) {
            Err(error) if is_missing(&error) => Read::Absent,
            Err(_) => Read::Unreadable,
            Ok(bytes) => match self.crypt.decrypt_string(&bytes) {
                Ok(value) => Read::Value(value),
                Err(_) => Read::Unreadable,
            },
        }
    }

    /// `readOrganisationSecretEntry`: a missing or unreadable file is `absent` there.
    fn organisation(&self, name: &str) -> Result<Read, String> {
        let path = self.file("organisation-secrets", "secret-", name, ".bin", "secret")?;
        let Ok(bytes) = std::fs::read(&path) else {
            return Ok(Read::Absent);
        };
        Ok(match self.crypt.decrypt_string(&bytes) {
            Ok(value) => Read::Value(value),
            Err(_) => Read::Unreadable,
        })
    }

    /// `resolveAnyEntry(options, name, null)`: a secret (or a reference, followed), then a
    /// variable.
    fn shared(&self, name: &str) -> Result<Read, String> {
        let stored =
            self.decrypted(&self.file("module-secrets", "secret-", name, ".bin", "secret")?);
        let resolved = match stored {
            Read::Absent => {
                let path = self.file("module-secrets", "reference-", name, ".json", "reference")?;
                match std::fs::read(&path) {
                    Err(error) if is_missing(&error) => Read::Absent,
                    Err(_) => Read::Unreadable,
                    Ok(bytes) => match json_field(&bytes, "variable") {
                        Some(Value::String(variable)) if is_name(&variable) => {
                            match std::env::var_os(&variable) {
                                Some(value) if !value.is_empty() => {
                                    Read::Value(value.to_string_lossy().into_owned())
                                }
                                _ => Read::Dangling(variable),
                            }
                        }
                        _ => Read::Unreadable,
                    },
                }
            }
            other => other,
        };
        if !matches!(resolved, Read::Absent) {
            return Ok(resolved);
        }
        let path = self.file("module-secrets", "variable-", name, ".json", "variable")?;
        Ok(match std::fs::read(&path) {
            Err(error) if is_missing(&error) => Read::Absent,
            Err(_) => Read::Unreadable,
            Ok(bytes) => match json_field(&bytes, "value") {
                Some(Value::String(value)) if !value.is_empty() => Read::Plain(value),
                _ => Read::Unreadable,
            },
        })
    }
}

/// `launchable(bin, { directories, cwd })`: what `ctx.exec`'s `spawn`, with no shell, would
/// find and could run, in libuv's order.
pub fn launchable(bin: &str, directories: &[String], cwd: &Path) -> bool {
    let windows = eo_process::Platform::current() == eo_process::Platform::Win32;
    let named = if windows {
        bin.contains(['\\', '/'])
    } else {
        bin.contains('/')
    };
    let from_cwd = |target: &str| cwd.join(target);
    let mut searched: Vec<PathBuf> = Vec::new();
    if windows {
        searched.push(cwd.to_path_buf());
    }
    searched.extend(directories.iter().map(|directory| from_cwd(directory)));
    let bases: Vec<PathBuf> = if named {
        vec![from_cwd(bin)]
    } else {
        searched
            .iter()
            .map(|directory| directory.join(bin))
            .collect()
    };
    let forms = |base: &Path| -> Vec<PathBuf> {
        if !windows {
            return vec![base.to_path_buf()];
        }
        let extension = Path::new(bin)
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase());
        let mut forms = Vec::new();
        if let Some(extension) = extension
            && extension != "bat"
            && extension != "cmd"
        {
            forms.push(base.to_path_buf());
        }
        let mut com = base.as_os_str().to_owned();
        com.push(".com");
        let mut exe = base.as_os_str().to_owned();
        exe.push(".exe");
        forms.push(PathBuf::from(com));
        forms.push(PathBuf::from(exe));
        forms
    };
    bases.iter().flat_map(|base| forms(base)).any(|candidate| {
        std::fs::metadata(&candidate).is_ok_and(|metadata| metadata.is_file())
            && (windows || eo_process::sys::executable(&candidate))
    })
}

/// `resolveModuleRun(manifest, { secrets, step: null, organisation, cwd })`. `files` is `None`
/// where nothing declared needs one read.
pub fn resolve_module_run(
    manifest: &Value,
    files: Option<&SecretFiles>,
    cwd: &Path,
) -> Result<ResolvedRun, String> {
    let directories = eo_process::search_path::search_directories(
        &eo_process::search_path::SearchPathOptions::default(),
    );
    let text_list = |key: &str| -> Vec<String> {
        manifest["needs"][key]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let bin: Vec<(String, bool)> = text_list("bin")
        .into_iter()
        .map(|name| {
            let found = launchable(&name, &directories, cwd);
            (name, found)
        })
        .collect();
    let mut env = Map::new();
    let mut variables = Vec::new();
    let mut statuses = Vec::new();
    for name in text_list("env") {
        let Some(files) = files else {
            statuses.push((name, EnvStatus::Unreadable));
            continue;
        };
        let status = match files.organisation(&name)? {
            Read::Unreadable => EnvStatus::Unreadable,
            Read::Value(value) => {
                env.insert(name.clone(), Value::String(value));
                EnvStatus::Set
            }
            _ => match files.shared(&name)? {
                Read::Value(value) => {
                    env.insert(name.clone(), Value::String(value));
                    EnvStatus::Set
                }
                Read::Plain(value) => {
                    env.insert(name.clone(), Value::String(value));
                    variables.push(name.clone());
                    EnvStatus::Set
                }
                Read::Unreadable => EnvStatus::Unreadable,
                Read::Dangling(variable) => EnvStatus::Dangling(variable),
                Read::Absent => EnvStatus::Unset,
            },
        };
        statuses.push((name, status));
    }
    Ok(ResolvedRun {
        readiness: Readiness { bin, env: statuses },
        env,
        variables,
    })
}

/// `names(list)`: `a`, `a and b`, `a, b and c`.
fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `moduleReadinessProblems(readiness)`.
pub fn readiness_problems(readiness: &Readiness) -> Vec<String> {
    let mut problems = Vec::new();
    let bins: Vec<String> = readiness
        .bin
        .iter()
        .filter(|(_, found)| !found)
        .map(|(name, _)| name.clone())
        .collect();
    let one = |list: &[String]| list.len() == 1;
    if !bins.is_empty() {
        problems.push(format!(
            "{} {} not installed here, or not on any PATH EO searches — install {}; EO never installs software itself",
            names(&bins),
            if one(&bins) { "is" } else { "are" },
            if one(&bins) { "it" } else { "them" }
        ));
    }
    let of = |wanted: &EnvStatus| -> Vec<String> {
        readiness
            .env
            .iter()
            .filter(|(_, status)| status == wanted)
            .map(|(name, _)| name.clone())
            .collect()
    };
    let unset = of(&EnvStatus::Unset);
    if !unset.is_empty() {
        problems.push(format!(
            "{} {} not set — add {} under Settings → Modules, or set {} on this step",
            names(&unset),
            if one(&unset) { "is" } else { "are" },
            if one(&unset) { "it" } else { "them" },
            if one(&unset) { "a value" } else { "values" }
        ));
    }
    let unreadable = of(&EnvStatus::Unreadable);
    if !unreadable.is_empty() {
        problems.push(format!(
            "EO cannot read {} — {} stored by another machine or before this one's keychain was reset; set {} again",
            names(&unreadable),
            if one(&unreadable) { "it was" } else { "they were" },
            if one(&unreadable) { "it" } else { "them" }
        ));
    }
    let dangling: Vec<(String, String)> = readiness
        .env
        .iter()
        .filter_map(|(name, status)| match status {
            EnvStatus::Dangling(variable) => Some((name.clone(), variable.clone())),
            _ => None,
        })
        .collect();
    if !dangling.is_empty() {
        let mut variables: Vec<String> = Vec::new();
        for (_, variable) in &dangling {
            if !variables.contains(variable) {
                variables.push(variable.clone());
            }
        }
        let read: Vec<String> = dangling
            .iter()
            .map(|(name, variable)| format!("{name} from its environment variable {variable}"))
            .collect();
        problems.push(format!(
            "EO is set to read {}, and {} {} missing or empty there — EO reads its environment when it starts, so set {} where EO is launched from and restart EO, or store {} instead under Settings → Modules",
            read.join(", and "),
            names(&variables),
            if one(&variables) { "is" } else { "are" },
            if one(&variables) { "it" } else { "them" },
            if dangling.len() == 1 { "a value" } else { "values" }
        ));
    }
    problems
}

/// `moduleReadinessRefusal(moduleName, readiness)`.
pub fn readiness_refusal(module_name: &str, readiness: &Readiness) -> Option<String> {
    let problems = readiness_problems(readiness);
    (!problems.is_empty()).then(|| {
        format!(
            "\"{module_name}\" was not run, because it is not ready on this machine: {}.",
            problems.join("; ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_missing_thing_is_named_at_once() {
        let readiness = Readiness {
            bin: vec![
                ("gh".into(), false),
                ("git".into(), true),
                ("jq".into(), false),
            ],
            env: vec![
                ("TOKEN".into(), EnvStatus::Unset),
                ("KEY".into(), EnvStatus::Dangling("MY_KEY".into())),
            ],
        };
        assert_eq!(
            readiness_refusal("Watch", &readiness).as_deref(),
            Some(
                "\"Watch\" was not run, because it is not ready on this machine: gh and jq are not installed here, or not on any PATH EO searches — install them; EO never installs software itself; TOKEN is not set — add it under Settings → Modules, or set a value on this step; EO is set to read KEY from its environment variable MY_KEY, and MY_KEY is missing or empty there — EO reads its environment when it starts, so set it where EO is launched from and restart EO, or store a value instead under Settings → Modules."
            )
        );
        assert_eq!(readiness_refusal("Watch", &Readiness::default()), None);
    }

    #[test]
    fn a_binary_is_found_as_spawn_finds_one() {
        let directories = vec!["/no/such/directory".to_owned(), "/bin".to_owned()];
        assert!(launchable("sh", &directories, Path::new("/")));
        assert!(!launchable(
            "no-such-program-anywhere",
            &directories,
            Path::new("/")
        ));
        assert!(launchable("bin/sh", &[], Path::new("/")));
    }
}
