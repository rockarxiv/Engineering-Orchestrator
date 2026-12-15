//! EO's Tauri 2 shell (`apps/shell`, rust/MIGRATION.md phase 4).
//!
//! The unchanged renderer in native windows, and EO's TypeScript backend beside them as a Node
//! process, joined by the link (LINK.md). A window's contract call goes through the [`router`]
//! of ported channels first and over the link otherwise. Since W8's L1 a launch that owns every
//! subsystem, with no kill switch set, spawns no backend: the core answers the windows alone.
//!
//! The core, the ported channels, the router and the link are `eo-core`'s (rust/eo-core, W8 K1),
//! re-exported here under the names they had when they were modules of this crate. This crate
//! and `eo-core-host` are the composition root: the one place that names a pack
//! ([`installed_packs`]).

pub mod backend;
pub mod bounds;
mod dialogs;
pub mod keychain;
mod monitor;
pub mod paths;
mod recovery;
mod shell;
mod ui;

pub use eo_core::{core, link, ported, router};

use eo_core::pack::Pack;
use shell::Shell;

/// The packs this installation is composed with: the developer pack.
pub fn installed_packs() -> Vec<Box<dyn Pack>> {
    vec![Box::new(eo_pack_developer::DeveloperPack)]
}

/// Hands the core [`installed_packs`], folded (`createEngine`'s `foldPacks` and `useRegistry`;
/// rust/W8.md R1), before anything reads the registry. Once per process: a second call (a test
/// binary's every test composes) finds them installed and does nothing. A pack that does not fold
/// is a programmer error in it, refused here as `foldPacks` throws.
pub fn compose() {
    if !eo_core::pack::installed().is_empty() {
        return;
    }
    if let Err(error) = eo_core::pack::install(installed_packs()) {
        // Two tests composing at once: the first installed the same packs.
        if eo_core::pack::installed().is_empty() {
            panic!("the installed packs do not compose: {error}");
        }
    }
}

/// Runs the shell until it exits.
///
/// Every process tree EO started (an agent's CLI, the provider host, a module host, a sign-in) is
/// ended on the way out (rust/eo-process): Tauri leaves through `process::exit` at the end of its
/// event loop, so nothing on this stack is dropped there, and the trees are ended at its `Exit`
/// event instead; the [`eo_process::ExitBackstop`] held here covers every other way out of `run`
/// (the app not building, or this thread unwinding).
pub fn run() {
    let _backstop = eo_process::ExitBackstop::new();
    compose();
    let context = tauri::generate_context!();
    let instance = paths::current_instance_name(&context.config().identifier);
    let builder = tauri::Builder::default();
    // WKWebView's `webViewWebContentProcessDidTerminate:`, which Tauri hands the app rather than a
    // window: the main window's is recovered as `render-process-gone` was (recovery.rs). The
    // canvas and the debug window are left as Electron left theirs.
    #[cfg(target_os = "macos")]
    let builder = builder.on_web_content_process_terminate(|webview| {
        if webview.label() != ui::MAIN {
            eprintln!(
                "[eo] the {} window's web content process terminated",
                webview.label()
            );
            return;
        }
        // WKWebView says the process went, not why.
        if let Some(shell) = Shell::get(tauri::Manager::app_handle(webview)) {
            shell.main_process_gone("abnormal-exit", None);
        }
    });
    let built = builder
        // First, so a second launch is turned away before anything else starts: it shows the
        // window that is already open, as Electron's `second-instance` does. One per data
        // directory, as Electron's lock is per `userData` (rust/W8.md LF-3): on Linux the D-Bus
        // name is keyed by it. The plugin keys macOS's socket and Windows' mutex by the app's
        // identifier alone and offers nothing else, so there two data directories still share one.
        .plugin(
            tauri_plugin_single_instance::Builder::new()
                .callback(|app, _args, _cwd| {
                    if let Some(shell) = Shell::get(app) {
                        shell.show_main();
                    }
                })
                .dbus_id(instance)
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![shell::eo_invoke, shell::eo_chrome])
        .setup(|app| {
            // GNOME's window-button layout, followed as Electron's overlay follows it (ui.rs).
            let handle = app.handle().clone();
            ui::watch_button_layout(move |layout| {
                if let Some(shell) = Shell::get(&handle) {
                    shell.button_layout_changed(&layout);
                }
            });
            // A backend that cannot start, or a database the core will not migrate where no
            // backend is spawned (rust/W8.md, L1), is said in a dialog, once the event loop can
            // draw one, rather than only in a terminal a person who opened the app does not have.
            if let Err(shell::Stopped { title, message }) = shell::start(app.handle()) {
                eprintln!("[eo-shell] {message}");
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    dialogs::error_box(app.clone(), title, message).await;
                    app.exit(1);
                });
            }
            Ok(())
        })
        .build(context);
    match built {
        Ok(app) => app.run(|app, event| {
            if let Some(shell) = Shell::get(app) {
                shell.on_run_event(&event);
            }
            if let tauri::RunEvent::Exit = event {
                end_all_process_trees();
            }
        }),
        Err(error) => {
            eprintln!("[eo-shell] {error}");
            end_all_process_trees();
            std::process::exit(1);
        }
    }
}

/// The quit hook: every live process tree killed, synchronously, before the process goes.
fn end_all_process_trees() {
    eo_process::kill_all_process_trees_sync();
}
