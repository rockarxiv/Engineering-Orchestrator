//! EO's Tauri 2 shell (`apps/shell`, rust/MIGRATION.md phase 4).
//!
//! The unchanged renderer in native windows, and EO's TypeScript backend beside them as a Node
//! process, joined by the link (LINK.md). A window's contract call goes through the [`router`]
//! of ported channels first and over the link otherwise.

pub mod backend;
pub mod bounds;
pub mod core;
mod dialogs;
pub mod keychain;
pub mod link;
mod monitor;
pub mod paths;
pub mod ported;
pub mod router;
mod shell;
mod ui;

use shell::Shell;

/// Runs the shell until it exits.
///
/// Every process tree EO started (an agent's CLI, the provider host, a module host, a sign-in) is
/// ended on the way out (rust/eo-process): Tauri leaves through `process::exit` at the end of its
/// event loop, so nothing on this stack is dropped there, and the trees are ended at its `Exit`
/// event instead; the [`eo_process::ExitBackstop`] held here covers every other way out of `run`
/// (the app not building, or this thread unwinding).
pub fn run() {
    let _backstop = eo_process::ExitBackstop::new();
    let built = tauri::Builder::default()
        // First, so a second launch is turned away before anything else starts: it shows the
        // window that is already open, as Electron's `second-instance` does.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(shell) = Shell::get(app) {
                shell.show_main();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![shell::eo_invoke, shell::eo_chrome])
        .setup(|app| {
            // A backend that cannot start is said in a dialog, once the event loop can draw
            // one, rather than only in a terminal a person who opened the app does not have.
            if let Err(message) = shell::start(app.handle()) {
                eprintln!("[eo-shell] {message}");
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    dialogs::error_box(app.clone(), "EO could not start".into(), message).await;
                    app.exit(1);
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!());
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
