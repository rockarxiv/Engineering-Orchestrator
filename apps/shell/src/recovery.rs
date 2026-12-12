//! The main window, kept from staying blank (EO-793): `recoverMainRenderer` in the Electron
//! build's `platform/electron.ts`, in the same words.
//!
//! A first page load can die, and a window whose page never loads is white and silent. So a
//! failed main-frame load and a web content process that has gone are each said in the log and
//! answered with a fresh load of EO's page, a little later each time, up to
//! [`MAIN_RENDERER_RELOADS`] times in the window's life. Past that the person is told, with a way
//! to try again, rather than left looking at nothing.
//!
//! Not reset by a load that worked: a page that loads and then dies every time would otherwise
//! reload forever. "Try again" is what resets it, because a person asked.
//!
//! A load that finishes after a failure this has heard of, and not yet answered with a fresh
//! load, is an error page finishing: it is not counted as the page having loaded, which is what
//! `openUserInterface` waits on ([`MainRecovery::counts_as_loaded`]).
//!
//! What each platform's webview says, and where it is heard ([`MainRecovery::hook`]):
//!
//! - **Linux** (WebKitGTK): `load-failed` and `web-process-terminated` on the `WebKitWebView`.
//! - **Windows** (WebView2): `NavigationCompleted` that did not succeed, and `ProcessFailed`
//!   for the page's renderer.
//! - **macOS** (WKWebView): `webViewWebContentProcessDidTerminate:`, which Tauri hands the app
//!   (`lib.rs`). WKWebView's failed navigations stay inside wry's navigation delegate, which hands
//!   on no failure, so a load that fails there is not heard.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{Manager, Url, WebviewWindow};

use crate::dialogs::{self, Question};

/// How many times the main window reloads a page that failed to load, or whose web content
/// process died, before it tells the person instead (EO-793).
pub const MAIN_RENDERER_RELOADS: u32 = 3;

/// The wait before the first reload; the second waits twice this, and so on.
pub const MAIN_RENDERER_RELOAD_DELAY: Duration = Duration::from_millis(1_000);

/// What a problem leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// A reload is already waiting: one failure can be reported twice (a web process that died
    /// also fails the load it was in), and is one reload, not two.
    Nothing,
    /// A fresh load, after `after`: attempt `attempt` of [`MAIN_RENDERER_RELOADS`].
    Reload { attempt: u32, after: Duration },
    /// Every reload is spent: the person is told.
    GiveUp,
}

/// The bookkeeping of `recoverMainRenderer`, apart from any window.
#[derive(Debug, Default)]
pub struct Recovery {
    reloads: u32,
    pending: bool,
    failed: bool,
    last_problem: String,
    /// The reload a finished load would be, until one has said so.
    reloading: Option<String>,
}

impl Recovery {
    /// A failed load or a gone web process, in words.
    pub fn problem(&mut self, problem: String) -> Next {
        self.last_problem = problem;
        self.failed = true;
        if self.pending {
            return Next::Nothing;
        }
        if self.reloads >= MAIN_RENDERER_RELOADS {
            return Next::GiveUp;
        }
        self.reloads += 1;
        self.pending = true;
        Next::Reload {
            attempt: self.reloads,
            after: MAIN_RENDERER_RELOAD_DELAY * self.reloads,
        }
    }

    /// A fresh load of EO's page is starting, which is what a later finished load is about.
    pub fn loading_again(&mut self) {
        self.pending = false;
        self.failed = false;
        self.reloading = Some(format!(
            " (reload {} of {MAIN_RENDERER_RELOADS})",
            self.reloads
        ));
    }

    /// The person pressed "Try again": the count starts over.
    pub fn try_again(&mut self) {
        self.reloads = 0;
        self.loading_again();
        self.reloading = Some(", as the person asked".to_owned());
    }

    /// A load finished. Where it was a reload's and EO's page loaded, rather than an error page,
    /// the log line that says so, once: what a person reading the log, or a test watching from
    /// outside the page, has to go on once a crash took the page's own voice with it.
    pub fn finished(&mut self) -> Option<String> {
        if self.failed {
            return None;
        }
        self.reloading
            .take()
            .map(|which| format!("[eo] the main window loaded again{which}"))
    }

    /// Whether a finished load is EO's page having loaded, rather than an error page finishing.
    pub fn counts_as_loaded(&self) -> bool {
        !self.failed
    }

    pub fn last_problem(&self) -> &str {
        &self.last_problem
    }
}

/// The log line and the dialog's words when every reload is spent.
pub fn giving_up(last_problem: &str) -> (String, Question) {
    let said = format!(
        "[eo] the main window still could not load after {MAIN_RENDERER_RELOADS} reloads (last: {last_problem}); telling the person rather than leaving it blank"
    );
    let question = Question {
        title: "EO could not load its window".into(),
        message: "EO's window could not be loaded".into(),
        detail: format!(
            "EO tried {} times and gave up. The last problem was: {last_problem}.\n\n\
             Agents, syncing and anything else that needs your keychain wait until the window has loaded. \
             Try again, or quit EO and start it again; EO's log has a line for each attempt.",
            MAIN_RENDERER_RELOADS + 1
        ),
        buttons: vec!["Try again".into(), "Close".into()],
        default_index: 0,
        cancel_index: 1,
    };
    (said, question)
}

/// How a gone web content process is said: Electron's `render-process-gone` reasons, and the
/// exit code where the platform reports one. `None` when the process was asked to end (the
/// window closing, the app quitting), which a reload would fight: Electron's `clean-exit`.
pub fn renderer_gone(reason: &str, exit_code: Option<i32>) -> (String, Option<String>) {
    let said = match exit_code {
        Some(code) => format!("{reason} (exit code {code})"),
        None => reason.to_owned(),
    };
    let log = format!("[eo] the main window's renderer process is gone: {said}");
    let problem = (reason != "clean-exit").then(|| format!("the renderer process {said}"));
    (log, problem)
}

/// How a failed main-frame load is said: `did-fail-load`'s line and problem.
// Unused on macOS: wry does not pass on WKWebView's failed loads.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn failed_load(url: &str, description: &str, code: i64) -> (String, String) {
    (
        format!("[eo] the main window failed to load {url}: {description} (error {code})"),
        format!("{description} (error {code})"),
    )
}

/// One main window's recovery: its bookkeeping, and the address of EO's page, which a fresh
/// load goes to (Electron's `loadRenderer(window)`: the page, with no route).
#[derive(Default)]
pub struct MainRecovery {
    state: Mutex<Recovery>,
    page: Mutex<Option<Url>>,
}

impl MainRecovery {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn state(&self) -> std::sync::MutexGuard<'_, Recovery> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether a finished load is EO's page having loaded ([`Recovery::counts_as_loaded`]).
    pub fn counts_as_loaded(&self) -> bool {
        self.state().counts_as_loaded()
    }

    /// A load of the main window finished ([`Recovery::finished`]).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn load_finished(&self) {
        let said = self.state().finished();
        if let Some(said) = said {
            eprintln!("{said}");
        }
    }

    /// Hears the window's webview, and remembers the page it was made with.
    pub fn hook(self: &Arc<Self>, window: &WebviewWindow) {
        if let Ok(url) = window.url() {
            *self
                .page
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(url);
        }
        #[cfg(target_os = "linux")]
        linux::hook(self, window);
        #[cfg(windows)]
        windows::hook(self, window);
    }

    /// `did-fail-load` on the main frame, other than a navigation another replaced.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn load_failed(
        self: &Arc<Self>,
        window: &WebviewWindow,
        url: &str,
        description: &str,
        code: i64,
    ) {
        let (said, problem) = failed_load(url, description, code);
        eprintln!("{said}");
        self.problem(window, problem);
    }

    /// `render-process-gone`.
    pub fn process_gone(
        self: &Arc<Self>,
        window: &WebviewWindow,
        reason: &str,
        exit_code: Option<i32>,
    ) {
        let (said, problem) = renderer_gone(reason, exit_code);
        eprintln!("{said}");
        if let Some(problem) = problem {
            self.problem(window, problem);
        }
    }

    fn problem(self: &Arc<Self>, window: &WebviewWindow, problem: String) {
        if !alive(window) {
            return;
        }
        let next = self.state().problem(problem);
        match next {
            Next::Nothing => {}
            Next::Reload { attempt, after } => {
                eprintln!("[eo] reloading the main window ({attempt} of {MAIN_RENDERER_RELOADS})");
                let recovery = Arc::clone(self);
                let window = window.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(after).await;
                    if alive(&window) {
                        recovery.load_again(&window, false);
                    }
                });
            }
            Next::GiveUp => self.give_up(window),
        }
    }

    fn load_again(&self, window: &WebviewWindow, asked: bool) {
        {
            let mut state = self.state();
            if asked {
                state.try_again();
            } else {
                state.loading_again();
            }
        }
        let page = self
            .page
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let loaded = match page {
            Some(page) => window.navigate(page),
            None => window.reload(),
        };
        if let Err(error) = loaded {
            eprintln!("[eo] a window's page did not load: {error}");
        }
    }

    fn give_up(self: &Arc<Self>, window: &WebviewWindow) {
        let (said, question) = giving_up(self.state().last_problem());
        eprintln!("{said}");
        let _ = window.show();
        let recovery = Arc::clone(self);
        let window = window.clone();
        tauri::async_runtime::spawn(async move {
            let answer = dialogs::error_question(window.app_handle().clone(), question).await;
            if answer != Some(0) || !alive(&window) {
                return;
            }
            eprintln!("[eo] reloading the main window, as the person asked");
            recovery.load_again(&window, true);
        });
    }
}

/// Alive, as opposed to closed-but-still-referenced.
fn alive(window: &WebviewWindow) -> bool {
    window
        .app_handle()
        .get_webview_window(window.label())
        .is_some()
}

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::Arc;

    use tauri::WebviewWindow;
    use webkit2gtk::{
        LoadEvent, NetworkError, PolicyError, WebProcessTerminationReason, WebViewExt,
    };

    use super::MainRecovery;

    /// `load-failed` and `web-process-terminated`, connected on the main thread.
    pub fn hook(recovery: &Arc<MainRecovery>, window: &WebviewWindow) {
        let recovery = Arc::clone(recovery);
        let target = window.clone();
        let _ = window.with_webview(move |webview| {
            let webview = webview.inner();
            let failed = (Arc::clone(&recovery), target.clone());
            webview.connect_load_failed(move |_, _event: LoadEvent, uri, error| {
                // A navigation another replaced (a reload, this one included), or one the shell
                // turned away to the person's browser, rather than one that failed: Chromium's
                // ERR_ABORTED.
                let replaced = error.matches(NetworkError::Cancelled)
                    || error.matches(PolicyError::FrameLoadInterruptedByPolicyChange);
                if !replaced {
                    let code = i64::from(error.code());
                    failed.0.load_failed(&failed.1, uri, error.message(), code);
                }
                // WebKit's own error page is left to draw, as Chromium's is.
                false
            });
            let finished = Arc::clone(&recovery);
            webview.connect_load_changed(move |_, event| {
                if event == LoadEvent::Finished {
                    finished.load_finished();
                }
            });
            webview.connect_web_process_terminated(move |_, reason| {
                let reason = match reason {
                    WebProcessTerminationReason::Crashed => "crashed",
                    WebProcessTerminationReason::ExceededMemoryLimit => "oom",
                    // Asked to end by the app itself.
                    WebProcessTerminationReason::TerminatedByApi => "clean-exit",
                    _ => "abnormal-exit",
                };
                recovery.process_gone(&target, reason, None);
            });
        });
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use std::sync::Arc;

    use tauri::WebviewWindow;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_REASON, COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED,
        COREWEBVIEW2_PROCESS_FAILED_REASON_LAUNCH_FAILED,
        COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY,
        COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED, COREWEBVIEW2_WEB_ERROR_STATUS,
        COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED, ICoreWebView2ProcessFailedEventArgs2,
    };
    use webview2_com::{NavigationCompletedEventHandler, ProcessFailedEventHandler};
    use windows_core::{BOOL, Interface};

    use super::MainRecovery;

    /// `NavigationCompleted` and `ProcessFailed` on the page's `ICoreWebView2`, added on the
    /// thread that owns it.
    ///
    /// SAFETY, for every `unsafe` below: each is a plain COM call on the live `ICoreWebView2`
    /// Tauri hands this closure, on the webview's own thread, or on the arguments an event hands
    /// its handler for the length of the call, with out-pointers to locals.
    pub fn hook(recovery: &Arc<MainRecovery>, window: &WebviewWindow) {
        let recovery = Arc::clone(recovery);
        let target = window.clone();
        let _ = window.with_webview(move |webview| {
            let Ok(core) = (unsafe { webview.controller().CoreWebView2() }) else {
                return;
            };
            let (completed, completed_window) = (Arc::clone(&recovery), target.clone());
            let navigated =
                NavigationCompletedEventHandler::create(Box::new(move |webview, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut success = BOOL::default();
                    unsafe { args.IsSuccess(&mut success)? };
                    if success.as_bool() {
                        completed.load_finished();
                        return Ok(());
                    }
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    unsafe { args.WebErrorStatus(&mut status)? };
                    // A navigation another replaced, or one the shell turned away: ERR_ABORTED.
                    if status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                        return Ok(());
                    }
                    let url = webview
                        .and_then(|webview| {
                            let mut source = windows_core::PWSTR::null();
                            unsafe { webview.Source(&mut source) }.ok()?;
                            Some(webview2_com::take_pwstr(source))
                        })
                        .unwrap_or_default();
                    completed.load_failed(
                        &completed_window,
                        &url,
                        &format!("the web error status {}", status.0),
                        i64::from(status.0),
                    );
                    Ok(())
                }));
            let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                unsafe { args.ProcessFailedKind(&mut kind)? };
                // The page's own renderer. An unresponsive one is left alone, as Electron's
                // `unresponsive` was; a frame's or a helper's is not the page.
                if kind != COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                    return Ok(());
                }
                let mut reason = COREWEBVIEW2_PROCESS_FAILED_REASON::default();
                let mut exit_code = None;
                if let Ok(more) = args.cast::<ICoreWebView2ProcessFailedEventArgs2>() {
                    let _ = unsafe { more.Reason(&mut reason) };
                    let mut code = 0_i32;
                    if unsafe { more.ExitCode(&mut code) }.is_ok() {
                        exit_code = Some(code);
                    }
                }
                let reason = match reason {
                    _ if exit_code == Some(0) => "clean-exit",
                    COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED => "crashed",
                    COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED => "killed",
                    COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY => "oom",
                    COREWEBVIEW2_PROCESS_FAILED_REASON_LAUNCH_FAILED => "launch-failed",
                    _ => "abnormal-exit",
                };
                recovery.process_gone(&target, reason, exit_code);
                Ok(())
            }));
            let mut token = 0_i64;
            if let Err(error) = unsafe { core.add_NavigationCompleted(&navigated, &mut token) } {
                eprintln!("[eo-shell] the main window's failed loads cannot be heard: {error}");
            }
            if let Err(error) = unsafe { core.add_ProcessFailed(&failed, &mut token) } {
                eprintln!("[eo-shell] the main window's renderer cannot be watched: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_problem_reloads_a_little_later_then_the_person_is_told() {
        let mut recovery = Recovery::default();
        assert!(recovery.counts_as_loaded());
        for attempt in 1..=MAIN_RENDERER_RELOADS {
            let next = recovery.problem(format!("problem {attempt}"));
            assert_eq!(
                next,
                Next::Reload {
                    attempt,
                    after: MAIN_RENDERER_RELOAD_DELAY * attempt,
                }
            );
            // An error page finishing is not EO's page having loaded.
            assert!(!recovery.counts_as_loaded());
            recovery.loading_again();
            assert!(recovery.counts_as_loaded());
        }
        assert_eq!(recovery.problem("the last".into()), Next::GiveUp);
        assert_eq!(recovery.last_problem(), "the last");
        assert!(!recovery.counts_as_loaded());
        // Try again starts the count over.
        recovery.try_again();
        assert!(recovery.counts_as_loaded());
        assert!(matches!(
            recovery.problem("again".into()),
            Next::Reload { attempt: 1, .. }
        ));
    }

    #[test]
    fn a_reload_that_loads_says_so_once() {
        let mut recovery = Recovery::default();
        // The first load is no reload.
        assert_eq!(recovery.finished(), None);
        recovery.problem("the renderer process crashed".into());
        // The error page, or the dying load, finishing before the reload starts.
        assert_eq!(recovery.finished(), None);
        recovery.loading_again();
        assert_eq!(
            recovery.finished().as_deref(),
            Some("[eo] the main window loaded again (reload 1 of 3)")
        );
        assert_eq!(recovery.finished(), None);
        // A reload whose load failed says nothing; the next reload's does.
        recovery.problem("crashed".into());
        recovery.loading_again();
        recovery.problem("Could not connect (error 2)".into());
        assert_eq!(recovery.finished(), None);
        recovery.loading_again();
        assert_eq!(
            recovery.finished().as_deref(),
            Some("[eo] the main window loaded again (reload 3 of 3)")
        );
        recovery.problem("crashed".into());
        recovery.try_again();
        assert_eq!(
            recovery.finished().as_deref(),
            Some("[eo] the main window loaded again, as the person asked")
        );
    }

    #[test]
    fn one_failure_said_twice_is_one_reload() {
        let mut recovery = Recovery::default();
        assert!(matches!(
            recovery.problem("the renderer process crashed".into()),
            Next::Reload { attempt: 1, .. }
        ));
        assert_eq!(
            recovery.problem("Load cancelled (error 302)".into()),
            Next::Nothing
        );
        assert_eq!(recovery.last_problem(), "Load cancelled (error 302)");
        recovery.loading_again();
        assert!(matches!(
            recovery.problem("crashed again".into()),
            Next::Reload { attempt: 2, .. }
        ));
    }

    #[test]
    fn a_load_that_worked_does_not_reset_the_count() {
        let mut recovery = Recovery::default();
        for _ in 0..MAIN_RENDERER_RELOADS {
            assert!(matches!(
                recovery.problem("crashed".into()),
                Next::Reload { .. }
            ));
            recovery.loading_again();
            assert!(recovery.counts_as_loaded());
        }
        assert_eq!(recovery.problem("crashed".into()), Next::GiveUp);
    }

    #[test]
    fn the_words_are_electrons() {
        assert_eq!(
            renderer_gone("crashed", Some(139)),
            (
                "[eo] the main window's renderer process is gone: crashed (exit code 139)".into(),
                Some("the renderer process crashed (exit code 139)".into())
            )
        );
        assert_eq!(
            renderer_gone("oom", None).1.as_deref(),
            Some("the renderer process oom")
        );
        // Asked to end: said, and not reloaded.
        assert_eq!(renderer_gone("clean-exit", Some(0)).1, None);
        assert_eq!(
            failed_load("tauri://localhost/index.html", "Not found", 404),
            (
                "[eo] the main window failed to load tauri://localhost/index.html: Not found (error 404)".into(),
                "Not found (error 404)".into()
            )
        );
        let (said, question) = giving_up("the renderer process crashed");
        assert_eq!(
            said,
            "[eo] the main window still could not load after 3 reloads (last: the renderer process crashed); telling the person rather than leaving it blank"
        );
        assert_eq!(question.title, "EO could not load its window");
        assert_eq!(question.message, "EO's window could not be loaded");
        assert!(question.detail.starts_with(
            "EO tried 4 times and gave up. The last problem was: the renderer process crashed.\n\n"
        ));
        assert_eq!(question.buttons, ["Try again", "Close"]);
        assert_eq!((question.default_index, question.cancel_index), (0, 1));
    }
}
