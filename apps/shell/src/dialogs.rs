//! The Platform's dialogs: file pickers, `askQuestion` and `showErrorBox`.
//!
//! File pickers are `tauri-plugin-dialog` everywhere. Message boxes are the plugin on macOS and
//! Windows, and GTK's own `GtkMessageDialog` on Linux, which is what Electron shows there. The
//! plugin's Linux message boxes cannot be used: tauri 2.13 links GTK 0.19 and the plugin's rfd
//! 0.17 links GTK 0.18, so the plugin is built with rfd's XDG-portal backend, and that backend
//! draws message boxes by running `zenity`, which a desktop need not have.

use std::path::PathBuf;

use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, FilePath};

use crate::link::Args;

/// The window a dialog should be modal to: the focused one, else the main one.
fn parent(app: &AppHandle) -> Option<WebviewWindow> {
    let windows = app.webview_windows();
    windows
        .values()
        .find(|window| window.is_focused().unwrap_or(false))
        .cloned()
        .or_else(|| windows.get("main").cloned())
        .or_else(|| windows.values().next().cloned())
}

fn to_path(path: FilePath) -> Option<String> {
    path.into_path()
        .ok()
        .map(|path: PathBuf| path.to_string_lossy().into_owned())
}

fn file_dialog(
    app: &AppHandle,
    args: &Args<'_>,
) -> tauri_plugin_dialog::FileDialogBuilder<tauri::Wry> {
    let mut dialog = app.dialog().file().set_title(args.string("title"));
    if let Some(window) = parent(app) {
        dialog = dialog.set_parent(&window);
    }
    for (name, extensions) in args.filters() {
        let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
        dialog = dialog.add_filter(name, &extensions);
    }
    dialog
}

/// `pickDirectory`: a path, or `None` when cancelled.
pub async fn pick_directory(app: AppHandle, args: serde_json::Value) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        file_dialog(&app, &Args(&args))
            .blocking_pick_folder()
            .and_then(to_path)
    })
    .await
    .ok()
    .flatten()
}

/// `pickFile`: the chosen paths, empty when cancelled; one unless `multiple`.
pub async fn pick_file(app: AppHandle, args: serde_json::Value) -> Vec<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let args = Args(&args);
        let dialog = file_dialog(&app, &args);
        if args.bool("multiple") {
            dialog
                .blocking_pick_files()
                .unwrap_or_default()
                .into_iter()
                .filter_map(to_path)
                .collect()
        } else {
            dialog
                .blocking_pick_file()
                .and_then(to_path)
                .into_iter()
                .collect()
        }
    })
    .await
    .unwrap_or_default()
}

/// `saveFile`: a path, or `None` when cancelled.
pub async fn save_file(app: AppHandle, args: serde_json::Value) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let args = Args(&args);
        let mut dialog = file_dialog(&app, &args);
        if let Some(default) = args.str("defaultPath") {
            let default = PathBuf::from(default);
            match (default.parent(), default.file_name()) {
                (Some(directory), Some(name)) if !directory.as_os_str().is_empty() => {
                    dialog = dialog
                        .set_directory(directory)
                        .set_file_name(name.to_string_lossy());
                }
                _ => dialog = dialog.set_file_name(default.to_string_lossy()),
            }
        }
        dialog.blocking_save_file().and_then(to_path)
    })
    .await
    .ok()
    .flatten()
}

/// What `askQuestion` shows.
pub struct Question {
    pub title: String,
    pub message: String,
    pub detail: String,
    pub buttons: Vec<String>,
    /// The button Enter presses. The plugin's message boxes (macOS, Windows) cannot be given one.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub default_index: usize,
    /// What dismissing the box answers (Electron's `cancelId`): the default, unless a box says
    /// otherwise.
    pub cancel_index: usize,
}

impl Question {
    pub fn from_args(args: &Args<'_>) -> Self {
        let buttons = args.strings("buttons");
        let default_index = args
            .i64("defaultIndex")
            .and_then(|index| usize::try_from(index).ok())
            .unwrap_or(0);
        let default_index = default_index.min(buttons.len().saturating_sub(1));
        Self {
            title: args.string("title"),
            message: args.string("message"),
            detail: args.string("detail"),
            default_index,
            cancel_index: default_index,
            buttons,
        }
    }
}

/// The plugin's buttons for a question's, and the index each of its answers means. Electron's
/// `cancelId` is the default, so dismissing the box answers it.
#[cfg(any(not(target_os = "linux"), test))]
mod plugin_buttons {
    use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogResult};

    pub fn buttons(labels: &[String]) -> MessageDialogButtons {
        match labels {
            [] => MessageDialogButtons::Ok,
            [one] => MessageDialogButtons::OkCustom(one.clone()),
            [one, two] => MessageDialogButtons::OkCancelCustom(one.clone(), two.clone()),
            [one, two, three, ..] => {
                MessageDialogButtons::YesNoCancelCustom(one.clone(), two.clone(), three.clone())
            }
        }
    }

    pub fn index(result: &MessageDialogResult, labels: &[String], default: usize) -> usize {
        let at = |position: usize| {
            if labels.len() > position {
                position
            } else {
                default
            }
        };
        match result {
            MessageDialogResult::Custom(label) => labels
                .iter()
                .position(|candidate| candidate == label)
                .unwrap_or(default),
            MessageDialogResult::Ok | MessageDialogResult::Yes => at(0),
            MessageDialogResult::No => at(1),
            MessageDialogResult::Cancel => default,
        }
    }
}

/// `askQuestion`: the index of the button pressed; the default when the box is dismissed.
pub async fn ask(app: AppHandle, question: Question) -> Option<usize> {
    show_question(app, question, false).await
}

/// A question with an error's icon, as Electron's `showMessageBox({ type: "error" })`: the
/// index of the button pressed, or the box's `cancel_index` when it is dismissed.
pub async fn error_question(app: AppHandle, question: Question) -> Option<usize> {
    show_question(app, question, true).await
}

async fn show_question(app: AppHandle, question: Question, error: bool) -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        let kind = if error {
            gtk::MessageType::Error
        } else {
            gtk::MessageType::Warning
        };
        gtk_dialogs::show(&app, kind, question).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        use tauri_plugin_dialog::MessageDialogKind;
        if question.buttons.len() > 3 {
            eprintln!(
                "[eo-shell] a question offered {} buttons; this platform's dialog shows three",
                question.buttons.len()
            );
        }
        let text = if question.detail.is_empty() {
            question.message.clone()
        } else {
            format!("{}\n\n{}", question.message, question.detail)
        };
        let mut dialog = app
            .dialog()
            .message(text)
            .title(question.title.clone())
            .kind(if error {
                MessageDialogKind::Error
            } else {
                MessageDialogKind::Warning
            })
            .buttons(plugin_buttons::buttons(&question.buttons));
        if let Some(window) = parent(&app) {
            dialog = dialog.parent(&window);
        }
        let result =
            tauri::async_runtime::spawn_blocking(move || dialog.blocking_show_with_result())
                .await
                .ok()?;
        Some(plugin_buttons::index(
            &result,
            &question.buttons,
            question.cancel_index,
        ))
    }
}

/// `showErrorBox`: an error message with one button, waited on, as Electron's is synchronous.
pub async fn error_box(app: AppHandle, title: String, message: String) {
    #[cfg(target_os = "linux")]
    {
        let question = Question {
            title: title.clone(),
            message: title,
            detail: message,
            buttons: vec!["OK".into()],
            default_index: 0,
            cancel_index: 0,
        };
        let _ = gtk_dialogs::show(&app, gtk::MessageType::Error, question).await;
    }
    #[cfg(not(target_os = "linux"))]
    {
        use tauri_plugin_dialog::MessageDialogKind;
        let dialog = app
            .dialog()
            .message(message)
            .title(title)
            .kind(MessageDialogKind::Error);
        let _ = tauri::async_runtime::spawn_blocking(move || dialog.blocking_show()).await;
    }
}

#[cfg(target_os = "linux")]
mod gtk_dialogs {
    use gtk::prelude::*;
    use tauri::AppHandle;

    use super::Question;

    /// A `GtkMessageDialog`, as Electron's `dialog.showMessageBox` draws one on Linux: the
    /// message as its primary text, the detail as its secondary text, one response per button,
    /// modal to the focused window, and Escape or the close button answering `cancel_index`.
    pub async fn show(
        app: &AppHandle,
        kind: gtk::MessageType,
        question: Question,
    ) -> Option<usize> {
        let (answer, answered) = tokio::sync::oneshot::channel::<usize>();
        let default = question.default_index;
        let cancel = question.cancel_index;
        let handle = app.clone();
        app.run_on_main_thread(move || {
            // GTK's objects live on the main thread, so the parent is found there.
            let parent = super::parent(&handle).and_then(|window| window.gtk_window().ok());
            let dialog = gtk::MessageDialog::new(
                parent.as_ref(),
                gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
                kind,
                gtk::ButtonsType::None,
                &question.message,
            );
            dialog.set_title(&question.title);
            if !question.detail.is_empty() {
                dialog.set_secondary_text(Some(&question.detail));
            }
            let response =
                |index: usize| gtk::ResponseType::Other(u16::try_from(index).unwrap_or(u16::MAX));
            for (index, label) in question.buttons.iter().enumerate() {
                dialog.add_button(label, response(index));
            }
            if question.buttons.is_empty() {
                dialog.add_button("OK", response(0));
            }
            dialog.set_default_response(response(default));
            let answer = std::cell::Cell::new(Some(answer));
            dialog.connect_response(move |dialog, response| {
                let index = match response {
                    gtk::ResponseType::Other(index) => usize::from(index),
                    // Escape, or the window's close button: Electron's `cancelId`.
                    _ => cancel,
                };
                if let Some(answer) = answer.take() {
                    let _ = answer.send(index);
                }
                dialog.close();
            });
            dialog.show_all();
            dialog.present();
        })
        .ok()?;
        answered.await.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogResult};

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_question_is_read_from_its_call() {
        let args = json!({
            "title": "Agents are working",
            "message": "Close EO?",
            "detail": "Two agents are working.",
            "buttons": ["Keep EO open", "Close when finished", "Stop agents and close"],
            "defaultIndex": 0
        });
        let question = Question::from_args(&Args(&args));
        assert_eq!(question.buttons.len(), 3);
        assert_eq!(question.default_index, 0);
        assert_eq!(question.cancel_index, 0);
        assert_eq!(question.detail, "Two agents are working.");
        let args = json!({ "buttons": ["One"], "defaultIndex": 7 });
        assert_eq!(Question::from_args(&Args(&args)).default_index, 0);
    }

    #[test]
    fn the_plugins_answers_map_back_to_button_indices() {
        let three = labels(&[
            "Keep EO open",
            "Close when finished",
            "Stop agents and close",
        ]);
        assert!(matches!(
            plugin_buttons::buttons(&three),
            MessageDialogButtons::YesNoCancelCustom(a, b, c) if a.as_str() == three[0] && b.as_str() == three[1] && c.as_str() == three[2]
        ));
        assert_eq!(
            plugin_buttons::index(
                &MessageDialogResult::Custom("Close when finished".into()),
                &three,
                0
            ),
            1
        );
        assert_eq!(
            plugin_buttons::index(
                &MessageDialogResult::Custom("Stop agents and close".into()),
                &three,
                0
            ),
            2
        );
        assert_eq!(
            plugin_buttons::index(&MessageDialogResult::Cancel, &three, 0),
            0
        );
        let two = labels(&["Try again", "Close"]);
        assert!(matches!(
            plugin_buttons::buttons(&two),
            MessageDialogButtons::OkCancelCustom(a, b) if a == "Try again" && b == "Close"
        ));
        assert_eq!(plugin_buttons::index(&MessageDialogResult::Ok, &two, 1), 0);
        assert_eq!(plugin_buttons::index(&MessageDialogResult::No, &two, 0), 1);
        assert!(matches!(
            plugin_buttons::buttons(&[]),
            MessageDialogButtons::Ok
        ));
    }
}
