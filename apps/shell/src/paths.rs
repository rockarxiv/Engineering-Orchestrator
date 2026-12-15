//! Where EO keeps its data: exactly the directory the Electron app uses.
//!
//! Electron's `app.getPath("userData")` is `appData` joined with the app's name, and the name is
//! `package.json`'s `productName`, "EO" (apps/desktop/package.json says why it is set). `appData`
//! is Chromium's `DIR_APP_DATA` as Electron resolves it (`shell/common/electron_paths.h`,
//! `chrome/common/chrome_paths_*.cc`):
//!
//! - **linux:** `$XDG_CONFIG_HOME`, or `~/.config` when that is unset or empty
//!   (`base::nix::GetXDGDirectory`): `~/.config/EO`.
//! - **darwin:** the user's `NSApplicationSupportDirectory`: `~/Library/Application Support/EO`.
//! - **win32:** `FOLDERID_RoamingAppData`, which is what `%APPDATA%` holds:
//!   `C:\Users\me\AppData\Roaming\EO`.
//!
//! `EO_SHELL_USER_DATA` replaces the whole answer, for tests and for running the shell beside a
//! real installation without touching it.
//!
//! Pure, and over strings rather than `Path`, so all three platforms' answers are tested on any
//! one of them.

/// The app's name, as Electron's `app.getName()` answers it.
pub const APP_NAME: &str = "EO";

/// The variable that names a data directory outright.
pub const OVERRIDE: &str = "EO_SHELL_USER_DATA";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    Darwin,
    Windows,
}

impl Os {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Darwin
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// Node's `process.platform` for this OS, which is what `hello.platform` carries.
    pub const fn node_platform(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Darwin => "darwin",
            Self::Windows => "win32",
        }
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

fn join(os: Os, base: &str, parts: &[&str]) -> String {
    let separator = if os == Os::Windows { '\\' } else { '/' };
    let mut path = base.trim_end_matches(['/', '\\']).to_owned();
    if path.is_empty() {
        // A root ("/") trimmed to nothing is still the root.
        path.push(separator);
    }
    for part in parts {
        if !path.ends_with(separator) {
            path.push(separator);
        }
        path.push_str(part);
    }
    path
}

/// Electron's `appData` for `os`, from the environment and the home directory.
pub fn app_data_dir(
    os: Os,
    env: &dyn Fn(&str) -> Option<String>,
    home: Option<&str>,
) -> Option<String> {
    match os {
        Os::Linux => non_empty(env("XDG_CONFIG_HOME"))
            .or_else(|| home.map(|home| join(os, home, &[".config"]))),
        Os::Darwin => home.map(|home| join(os, home, &["Library", "Application Support"])),
        Os::Windows => non_empty(env("APPDATA"))
            .or_else(|| {
                non_empty(env("USERPROFILE"))
                    .map(|profile| join(os, &profile, &["AppData", "Roaming"]))
            })
            .or_else(|| home.map(|home| join(os, home, &["AppData", "Roaming"]))),
    }
}

/// Electron's `userData` for `os`: `appData/EO`, unless `EO_SHELL_USER_DATA` names one.
pub fn user_data_dir(
    os: Os,
    env: &dyn Fn(&str) -> Option<String>,
    home: Option<&str>,
) -> Option<String> {
    if let Some(chosen) = non_empty(env(OVERRIDE)) {
        return Some(chosen);
    }
    app_data_dir(os, env, home).map(|app_data| join(os, &app_data, &[APP_NAME]))
}

/// This process's `userData`.
pub fn current_user_data_dir() -> Option<String> {
    let home = std::env::home_dir().map(|home| home.to_string_lossy().into_owned());
    user_data_dir(
        Os::current(),
        &|name| std::env::var(name).ok(),
        home.as_deref(),
    )
}

/// The name the single-instance lock holds for the data directory `user_data` (Electron's lock is
/// per `userData`, `ProcessSingleton`'s socket inside it): the app's `identifier` with the
/// directory's FNV-1a digest as one more D-Bus name element, so two shells on two data directories
/// run side by side and a second on the same one finds the first. The directory is read as it is
/// spelled, less trailing separators; [`current_instance_name`] resolves it first where it exists.
pub fn instance_name(identifier: &str, user_data: &str) -> String {
    let spelled = user_data.trim_end_matches(['/', '\\']);
    let spelled = if spelled.is_empty() {
        user_data
    } else {
        spelled
    };
    // FNV-1a, 64 bits: the same digest on every build and every platform.
    let digest = spelled
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    format!("{identifier}.u{digest:016x}")
}

/// [`instance_name`] for this process's `userData`, the directory resolved through its links where
/// it exists; the identifier alone where there is no data directory to key it by.
pub fn current_instance_name(identifier: &str) -> String {
    match current_user_data_dir() {
        Some(user_data) => {
            let resolved = std::fs::canonicalize(&user_data)
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or(user_data);
            instance_name(identifier, &resolved)
        }
        None => identifier.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn the_instance_lock_is_one_per_data_directory() {
        let one = instance_name("dev.eo.desktop", "/home/me/.config/EO");
        assert_eq!(one, instance_name("dev.eo.desktop", "/home/me/.config/EO/"));
        assert_ne!(
            one,
            instance_name("dev.eo.desktop", "/tmp/eo e2e/home/.config/Electron")
        );
        // The same digest on every build: a shell of another version finds this one.
        assert_eq!(one, "dev.eo.desktop.ue3914f32b0b125ec");
        // A D-Bus name element: letters, digits and underscores, not led by a digit.
        let element = one.rsplit('.').next().expect("an element");
        assert!(element.starts_with('u') && element.len() == 17);
        assert!(element.chars().all(|c| c.is_ascii_alphanumeric()));
        // The root keeps its separator.
        assert_ne!(
            instance_name("dev.eo.desktop", "/"),
            instance_name("dev.eo.desktop", "")
        );
    }

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn linux_is_the_xdg_config_directory() {
        assert_eq!(
            user_data_dir(Os::Linux, &env(&[]), Some("/home/me")).as_deref(),
            Some("/home/me/.config/EO")
        );
        assert_eq!(
            user_data_dir(
                Os::Linux,
                &env(&[("XDG_CONFIG_HOME", "/srv/conf")]),
                Some("/home/me")
            )
            .as_deref(),
            Some("/srv/conf/EO")
        );
        // Empty counts as unset, as base::nix::GetXDGDirectory reads it.
        assert_eq!(
            user_data_dir(
                Os::Linux,
                &env(&[("XDG_CONFIG_HOME", "")]),
                Some("/home/me/")
            )
            .as_deref(),
            Some("/home/me/.config/EO")
        );
        assert_eq!(
            user_data_dir(Os::Linux, &env(&[]), Some("/")).as_deref(),
            Some("/.config/EO")
        );
        assert_eq!(user_data_dir(Os::Linux, &env(&[]), None), None);
    }

    #[test]
    fn darwin_is_application_support() {
        assert_eq!(
            user_data_dir(
                Os::Darwin,
                &env(&[("XDG_CONFIG_HOME", "/ignored")]),
                Some("/Users/me")
            )
            .as_deref(),
            Some("/Users/me/Library/Application Support/EO")
        );
    }

    #[test]
    fn windows_is_roaming_app_data() {
        assert_eq!(
            user_data_dir(
                Os::Windows,
                &env(&[("APPDATA", r"C:\Users\me\AppData\Roaming")]),
                None
            )
            .as_deref(),
            Some(r"C:\Users\me\AppData\Roaming\EO")
        );
        assert_eq!(
            user_data_dir(Os::Windows, &env(&[("USERPROFILE", r"C:\Users\me")]), None).as_deref(),
            Some(r"C:\Users\me\AppData\Roaming\EO")
        );
    }

    #[test]
    fn the_override_wins_everywhere() {
        for os in [Os::Linux, Os::Darwin, Os::Windows] {
            assert_eq!(
                user_data_dir(
                    os,
                    &env(&[
                        (OVERRIDE, "/tmp/eo-test"),
                        ("APPDATA", "x"),
                        ("XDG_CONFIG_HOME", "y")
                    ]),
                    Some("/h")
                )
                .as_deref(),
                Some("/tmp/eo-test")
            );
        }
    }

    #[test]
    fn node_platform_names_match_process_platform() {
        assert_eq!(Os::Linux.node_platform(), "linux");
        assert_eq!(Os::Darwin.node_platform(), "darwin");
        assert_eq!(Os::Windows.node_platform(), "win32");
    }
}
