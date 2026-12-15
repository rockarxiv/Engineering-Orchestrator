//! Where the files EO reads or starts at runtime are (rust/W8.md N1; `resources.ts`'
//! `resolveResourcePaths`): the migrations, the role prompts, the gallery's bundled templates,
//! `moduleHost.mjs` and the Node that runs it, the `eo` MCP server and its supervisor, the provider
//! host, and the command Codex runs as EO's hook.
//!
//! **Packaged**, they are the bundle's `app-resources` directory, laid out as the Electron build
//! lays it out (`electron-builder.yml`'s `extraResources`), so the TypeScript backend handed the
//! bundle's resource directory (`hello.resourcesPath`) reads the same files the core does.
//! Tauri copies it there from `apps/shell/tauri.bundle.conf.json`. A build is packaged when its
//! executable sits where a Tauri bundle puts the main binary relative to its resources
//! (`tauri_utils::platform::resource_dir`) and `app-resources` is there: `../lib/EO` on Linux
//! (or `$APPDIR/usr/lib/EO` in an AppImage), `../Resources` on macOS, the executable's own
//! directory on Windows — never a Cargo output directory, which is where a development build runs.
//!
//! **Unpackaged**, they are the source tree, found from this crate's own directory as before
//! (`backend::development_entry`, `boot::migrate::development_source_main`).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The directory a bundle's resources are under, beside the TypeScript's `app-resources`.
pub const DIRECTORY: &str = "app-resources";

/// The bundle's name for its resource directory on Linux (`productName`, `tauri.conf.json`).
const PRODUCT: &str = "EO";

/// Which layout a bundle has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Linux,
    Mac,
    Windows,
}

impl Layout {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// A program's file name in this layout.
    fn exe(self, name: &str) -> String {
        match self {
            Self::Windows => format!("{name}.exe"),
            Self::Linux | Self::Mac => name.to_owned(),
        }
    }
}

/// The bundle's `app-resources` beside the executable at `exe`, for `layout`; `appdir` is an
/// AppImage's `$APPDIR`. None for a development build, or where there is none.
pub fn packaged_beside(exe: &Path, layout: Layout, appdir: Option<&Path>) -> Option<PathBuf> {
    let directory = exe.parent()?;
    // `is_cargo_target_directory`: a development build, whatever has been copied beside it.
    if directory.join(".cargo-lock").exists() {
        return None;
    }
    let candidates = match layout {
        Layout::Linux => {
            let mut candidates = vec![directory.join("../lib").join(PRODUCT)];
            if let Some(appdir) = appdir {
                candidates.push(appdir.join("usr/lib").join(PRODUCT));
            }
            candidates
        }
        Layout::Mac => vec![directory.join("../Resources")],
        Layout::Windows => vec![directory.to_path_buf()],
    };
    candidates
        .into_iter()
        .map(|root| root.join(DIRECTORY))
        .find(|resources| resources.is_dir())
        .map(|resources| std::fs::canonicalize(&resources).unwrap_or(resources))
}

/// This process's bundle's `app-resources`, found once from where it was started; None in
/// development.
pub fn packaged() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            let appdir = std::env::var_os("APPDIR").map(PathBuf::from);
            packaged_beside(&exe, Layout::current(), appdir.as_deref())
        })
        .as_deref()
}

/// The directory the TypeScript's `hello.resourcesPath` names (`process.resourcesPath`): the one
/// `app-resources` is in.
pub fn resources_path() -> Option<&'static Path> {
    packaged().and_then(Path::parent)
}

/// The files and programs EO reads and starts, in one bundle's `app-resources` (`root`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub root: PathBuf,
    pub layout: Layout,
}

impl Bundle {
    pub fn migrations(&self) -> PathBuf {
        self.root.join("migrations")
    }
    pub fn prompts(&self) -> PathBuf {
        self.root.join("prompts")
    }
    pub fn gallery(&self) -> PathBuf {
        self.root.join("gallery")
    }
    pub fn module_host(&self) -> PathBuf {
        self.root.join("modules").join("moduleHost.mjs")
    }
    /// `eoServer.mjs`: what `moduleHost.mjs` imports `checkAttachmentPath` from, and the `eo`
    /// server itself only where `eo-mcp-server` is not the default (Windows, until it is).
    pub fn eo_mcp_server_script(&self) -> PathBuf {
        self.root.join("mcp").join("eoServer.mjs")
    }
    /// The Node beside the app (rust/CORE.md §6, decision 2), which runs `moduleHost.mjs`.
    pub fn node(&self) -> PathBuf {
        self.root.join("node").join(self.layout.exe("node"))
    }
    pub fn provider_host(&self) -> PathBuf {
        self.root
            .join("provider-host")
            .join(self.layout.exe("eo-provider-host"))
    }
    pub fn mcp_server(&self) -> PathBuf {
        self.root
            .join("mcp-server")
            .join(self.layout.exe("eo-mcp-server"))
    }
    pub fn mcp_supervisor(&self) -> PathBuf {
        self.root
            .join("mcp-supervisor")
            .join(self.layout.exe("eo-mcp-supervisor"))
    }
    /// The command Codex runs as EO's `PreToolUse` hook, as a binary (`eo-codex-hook`, beside the
    /// provider host's crate): no Node in an agent's run.
    pub fn codex_search_hook_command(&self) -> PathBuf {
        self.root
            .join("codex-hook")
            .join(self.layout.exe("eo-codex-hook"))
    }
}

/// This process's bundle, or None in development.
pub fn bundle() -> Option<Bundle> {
    packaged().map(|root| Bundle {
        root: root.to_path_buf(),
        layout: Layout::current(),
    })
}

/// `resources.migrations`.
pub fn migrations_dir() -> PathBuf {
    bundle().map_or_else(
        crate::core::boot::migrate::development_migrations_dir,
        |bundle| bundle.migrations(),
    )
}

/// `resources.prompts`.
pub fn prompts_dir() -> PathBuf {
    bundle().map_or_else(
        || crate::ported::registry::development_prompts_dir(&crate::backend::development_entry()),
        |bundle| bundle.prompts(),
    )
}

/// `resources.gallery`.
pub fn gallery_dir() -> PathBuf {
    bundle().map_or_else(
        || crate::core::boot::migrate::development_source_main().join("../../resources/gallery"),
        |bundle| bundle.gallery(),
    )
}

/// `resources.eoMcpServer`.
pub fn eo_mcp_server_script() -> PathBuf {
    bundle().map_or_else(
        || {
            crate::core::boot::migrate::development_source_main()
                .join("mcp")
                .join("eoServer.mjs")
        },
        |bundle| bundle.eo_mcp_server_script(),
    )
}

/// `resources.codexSearchHookCommand`: the binary (`eo-codex-hook`) in a bundle, and in
/// development wherever a build of it sits beside the provider host this launch starts
/// (`provider_host_binary`, which skips a Cargo output directory beside this binary): the
/// provider host's crate builds both. Otherwise the TypeScript's script. Only a launch with no Node
/// names it from here (boot's `supervisor_start_options`, rust/W8.md L1b); a backend names its own
/// script, so a launch with Node runs the command it always has.
pub fn codex_search_hook_command() -> PathBuf {
    if let Some(bundle) = bundle() {
        return bundle.codex_search_hook_command();
    }
    crate::core::supervisor::install::provider_host_binary()
        .and_then(|host| codex_hook_beside(&host, Layout::current()))
        .unwrap_or_else(|| {
            crate::core::boot::migrate::development_source_main()
                .join("providers")
                .join("codexSearchHookCommand.mjs")
        })
}

/// `eo-codex-hook` beside the provider host at `host`, where a build of their crate left it.
pub fn codex_hook_beside(host: &Path, layout: Layout) -> Option<PathBuf> {
    let hook = host.parent()?.join(layout.exe("eo-codex-hook"));
    hook.is_file().then_some(hook)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("eo-resources-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn make(path: &Path) {
        std::fs::create_dir_all(path).expect("a directory");
    }

    #[test]
    fn a_linux_bundle_is_found_under_lib_beside_bin_or_in_an_appimage() {
        let root = scratch("linux");
        make(&root.join("usr/bin"));
        let exe = root.join("usr/bin/eo-shell");
        assert_eq!(packaged_beside(&exe, Layout::Linux, None), None);
        make(&root.join("usr/lib/EO/app-resources"));
        let found = packaged_beside(&exe, Layout::Linux, None).expect("found");
        assert!(found.ends_with("usr/lib/EO/app-resources"), "{found:?}");

        let image = scratch("appimage");
        make(&image.join("usr/lib/EO/app-resources"));
        let elsewhere = scratch("appimage-exe");
        make(&elsewhere);
        let found = packaged_beside(&elsewhere.join("eo-shell"), Layout::Linux, Some(&image))
            .expect("found in $APPDIR");
        assert!(found.starts_with(std::fs::canonicalize(&image).expect("real")));
        for directory in [root, image, elsewhere] {
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    #[test]
    fn mac_and_windows_bundles_are_where_tauri_puts_their_resources() {
        let root = scratch("mac");
        make(&root.join("EO.app/Contents/MacOS"));
        make(&root.join("EO.app/Contents/Resources/app-resources"));
        let exe = root.join("EO.app/Contents/MacOS/eo-shell");
        assert!(packaged_beside(&exe, Layout::Mac, None).is_some());
        assert_eq!(packaged_beside(&exe, Layout::Windows, None), None);

        let windows = scratch("windows");
        make(&windows.join("app-resources"));
        let exe = windows.join("eo-shell.exe");
        assert!(packaged_beside(&exe, Layout::Windows, None).is_some());
        // A development build is never packaged, whatever a bundle build copied beside it.
        std::fs::write(windows.join(".cargo-lock"), "").expect("a file");
        assert_eq!(packaged_beside(&exe, Layout::Windows, None), None);
        for directory in [root, windows] {
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    #[test]
    fn a_bundle_names_its_programs_for_its_layout() {
        let bundle = Bundle {
            root: PathBuf::from("/b/app-resources"),
            layout: Layout::Windows,
        };
        assert_eq!(
            bundle.node(),
            Path::new("/b/app-resources/node/node.exe").to_path_buf()
        );
        assert_eq!(
            bundle.codex_search_hook_command(),
            Path::new("/b/app-resources/codex-hook/eo-codex-hook.exe").to_path_buf()
        );
        let bundle = Bundle {
            layout: Layout::Linux,
            ..bundle
        };
        assert_eq!(
            bundle.provider_host(),
            Path::new("/b/app-resources/provider-host/eo-provider-host").to_path_buf()
        );
        assert_eq!(
            bundle.module_host(),
            Path::new("/b/app-resources/modules/moduleHost.mjs").to_path_buf()
        );
    }

    #[test]
    fn this_test_binary_is_a_development_build() {
        assert_eq!(packaged(), None);
        assert!(migrations_dir().ends_with("apps/desktop/src/main/db/migrations"));
        assert!(gallery_dir().ends_with("resources/gallery"));
        let hook = codex_search_hook_command();
        assert!(
            hook.ends_with("providers/codexSearchHookCommand.mjs")
                || hook.ends_with("eo-provider-host/target/release/eo-codex-hook"),
            "{hook:?}"
        );
    }

    #[test]
    fn the_codex_hook_is_the_build_beside_the_provider_host_where_there_is_one() {
        let root = scratch("hook");
        make(&root);
        let host = root.join("eo-provider-host");
        assert_eq!(codex_hook_beside(&host, Layout::Linux), None);
        std::fs::write(root.join("eo-codex-hook"), b"").expect("a file");
        assert_eq!(
            codex_hook_beside(&host, Layout::Linux),
            Some(root.join("eo-codex-hook"))
        );
        assert_eq!(codex_hook_beside(&host, Layout::Windows), None);
        let _ = std::fs::remove_dir_all(root);
    }
}
