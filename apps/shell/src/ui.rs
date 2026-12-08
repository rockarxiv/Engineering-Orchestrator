//! The three windows, as `apps/desktop/src/main/platform/electron.ts` builds them.
//!
//! - **main** (`createWindow`): 1100×720, no native title bar (`mainWindowChrome`): on macOS
//!   the traffic lights inset at (18, 10) over a hidden title; on Windows and Linux no
//!   decorations at all, minimum width 760, and the title bar overlay drawn by `bridge.js`.
//! - **canvas** (`createCanvasWindow`): a native frame, its saved bounds or 1100×760, at least
//!   480×360, `index.html?window=canvas#<path>`.
//! - **debug** (`createDebugWindow`): a native frame, its saved bounds or 1280×820, at least
//!   720×420, `index.html?window=debug#/`.
//!
//! Every window is shown when its page has loaded (Electron's `ready-to-show`), takes its title
//! from the page as a `BrowserWindow` does, and opens no window of its own: `window.open` and
//! `target=_blank` go to the person's browser (`denyWindowOpen`). Navigating away from the app
//! goes there too, rather than replacing EO in its own window.

use std::path::Path;
use std::sync::Arc;

use serde_json::json;
#[cfg(target_os = "macos")]
use tauri::LogicalPosition;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{AppHandle, LogicalSize, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;

use crate::bounds::{self, Bounds};
use crate::recovery::MainRecovery;

pub const MAIN: &str = "main";
pub const CANVAS: &str = "canvas";
pub const DEBUG: &str = "debug";

/// `TITLE_BAR_HEIGHT` in electron.ts.
pub const TITLE_BAR_HEIGHT: u32 = 51;
/// `MAIN_MIN_WIDTH` in electron.ts.
#[cfg(not(target_os = "macos"))]
pub const MAIN_MIN_WIDTH: f64 = 760.0;
/// The overlay's colours until the renderer says otherwise: the Claude theme's rail and ink.
pub const DEFAULT_TITLE_BAR: (&str, &str) = ("#1f1e1d", "#c3c1b8");

pub struct Sizes {
    pub default: (f64, f64),
    pub min: (f64, f64),
}

pub const CANVAS_SIZES: Sizes = Sizes {
    default: (1100.0, 760.0),
    min: (480.0, 360.0),
};
pub const DEBUG_SIZES: Sizes = Sizes {
    default: (1280.0, 820.0),
    min: (720.0, 420.0),
};

/// What `bridge.js` is told about the window it runs in.
pub fn bridge_config(
    label: &str,
    colours: (&str, &str),
    layout: &ButtonLayout,
) -> serde_json::Value {
    // Electron's View menu, which EO never replaced: Toggle Developer Tools in every window, on
    // Alt+Cmd+I on macOS and Ctrl+Shift+I elsewhere (`toggle_devtools`).
    let devtools = if cfg!(target_os = "macos") {
        json!({ "key": "i", "ctrl": false, "shift": false, "alt": true, "meta": true })
    } else {
        json!({ "key": "i", "ctrl": true, "shift": true, "alt": false, "meta": false })
    };
    if label != MAIN {
        return json!({ "window": label, "chrome": null, "devtools": devtools });
    }
    // Electron's overlay on Windows is three 46px buttons (138px); on Linux 32px each, where the
    // desktop's button layout says (`button_layout`).
    let controls = if cfg!(target_os = "macos") {
        serde_json::Value::Null
    } else {
        json!({
            "platform": if cfg!(windows) { "windows" } else { "linux" },
            "height": TITLE_BAR_HEIGHT,
            "buttonWidth": if cfg!(windows) { 46 } else { 32 },
            "leading": layout.leading,
            "trailing": layout.trailing,
        })
    };
    json!({
        "window": label,
        "chrome": {
            "color": colours.0,
            "symbolColor": colours.1,
            "controls": controls,
            "shortcuts": !cfg!(target_os = "macos"),
            "quitKey": cfg!(target_os = "linux"),
        },
        "devtools": devtools,
    })
}

/// Which window controls the overlay draws at each end of the title bar, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonLayout {
    pub leading: Vec<&'static str>,
    pub trailing: Vec<&'static str>,
}

impl Default for ButtonLayout {
    /// Every control at the right, as Windows has them and Linux does with no layout to follow.
    fn default() -> Self {
        Self {
            leading: Vec::new(),
            trailing: vec!["minimize", "maximize", "close"],
        }
    }
}

impl ButtonLayout {
    /// A GNOME `button-layout` (or GTK `gtk-decoration-layout`) value, read as Chromium reads
    /// it for Electron's overlay (`ParseButtonLayout`): before the colon the leading end, after
    /// it the trailing one, and of the names only `minimize`, `maximize` and `close`; anything
    /// else (`appmenu`, `icon`, `spacer`) draws nothing.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn parse(value: &str) -> Self {
        let mut layout = Self {
            leading: Vec::new(),
            trailing: Vec::new(),
        };
        let mut leading = true;
        for (side, names) in value.split(':').enumerate() {
            if side > 0 {
                leading = false;
            }
            for name in names.split(',') {
                let control = match name.trim() {
                    "minimize" => "minimize",
                    "maximize" => "maximize",
                    "close" => "close",
                    _ => continue,
                };
                if leading {
                    layout.leading.push(control);
                } else {
                    layout.trailing.push(control);
                }
            }
        }
        layout
    }
}

/// The desktop's window-button layout, as Electron's overlay follows it on Linux (EO-670): GNOME's
/// `org.gnome.desktop.wm.preferences` `button-layout` where that schema is installed, GTK's
/// `gtk-decoration-layout` where it is not (Chromium's `SettingsProviderGSettings`, falling back to
/// `SettingsProviderGtk`). Read on the main thread, at start ([`watch_button_layout`]), and held
/// for the bridge of each main window made after.
#[cfg(target_os = "linux")]
static BUTTON_LAYOUT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The layout the next main window's overlay is drawn with.
pub fn button_layout() -> ButtonLayout {
    #[cfg(target_os = "linux")]
    {
        let held = BUTTON_LAYOUT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(value) = held {
            return ButtonLayout::parse(&value);
        }
    }
    ButtonLayout::default()
}

#[cfg(target_os = "linux")]
thread_local! {
    /// The settings object whose `changed` signal is connected, kept for the app's life.
    static WATCHED: std::cell::RefCell<Option<gtk::gio::Settings>> = const { std::cell::RefCell::new(None) };
}

/// Reads the desktop's button layout and follows it: a change is handed to `changed` (the main
/// window's bridge), as Chromium redraws Electron's overlay when GNOME's setting changes. Called
/// on the main thread, once GTK is up (Tauri's `setup`). Nothing on other systems.
pub fn watch_button_layout(changed: impl Fn(ButtonLayout) + 'static) {
    #[cfg(target_os = "linux")]
    {
        use gtk::gio::prelude::*;
        use gtk::prelude::*;

        const SCHEMA: &str = "org.gnome.desktop.wm.preferences";
        const KEY: &str = "button-layout";
        let hold = |value: String| {
            *BUTTON_LAYOUT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(value);
        };
        let schema = gtk::gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup(SCHEMA, true))
            .filter(|schema| schema.has_key(KEY));
        if schema.is_some() {
            let settings = gtk::gio::Settings::new(SCHEMA);
            hold(settings.string(KEY).to_string());
            settings.connect_changed(Some(KEY), move |settings, key| {
                let value = settings.string(key).to_string();
                hold(value.clone());
                changed(ButtonLayout::parse(&value));
            });
            WATCHED.with(|watched| *watched.borrow_mut() = Some(settings));
        } else if let Some(settings) = gtk::Settings::default() {
            if let Some(value) = settings.gtk_decoration_layout() {
                hold(value.to_string());
            }
            settings.connect_gtk_decoration_layout_notify(move |settings| {
                let value = settings
                    .gtk_decoration_layout()
                    .map(|value| value.to_string())
                    .unwrap_or_default();
                hold(value.clone());
                changed(ButtonLayout::parse(&value));
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    drop(changed);
}

/// What `window.eo.versions` holds under the shell (rust/W8.md LF-3), where Electron's preload hands
/// the page `process.versions`, which names Electron and the Chromium it embeds: this shell's
/// framework and the engine its pages run in, Tauri's version and the platform webview's (WebKitGTK,
/// WKWebView's WebKit, WebView2). There is no Electron, Chromium or Node here to name.
pub fn versions() -> serde_json::Value {
    let mut versions = json!({ "tauri": tauri::VERSION });
    if let Ok(webview) = tauri::webview_version() {
        versions["webview"] = json!(webview);
    }
    versions
}

pub fn bridge_script(label: &str, colours: (&str, &str)) -> String {
    let mut config = bridge_config(label, colours, &button_layout());
    config["versions"] = versions();
    let config = crate::link::js_literal(&config);
    include_str!("bridge.js").replacen("__EO_SHELL_CONFIG__", &config, 1)
}

/// Whether `url` is EO's own page, which a window may navigate within.
pub fn is_app_url(url: &Url) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "http" | "https" => url.host_str() == Some("tauri.localhost"),
        "about" => true,
        _ => false,
    }
}

/// The app path a window loads: `index.html`, with the query that says which window it is
/// and the hash route it opens at, as Electron's `loadFile(indexHtml, { hash, search })`.
pub fn app_path(search: Option<&str>, hash: Option<&str>) -> String {
    let mut path = "index.html".to_owned();
    if let Some(search) = search {
        path.push('?');
        path.push_str(search);
    }
    if let Some(hash) = hash {
        path.push('#');
        path.push_str(hash);
    }
    path
}

/// What wry starts WebView2 with when it is given nothing (wry's `webview2/mod.rs`): the mini menu,
/// the PDF toolbar's and SmartScreen off, and media allowed to play, as Tauri's windows default to.
const WRY_WEBVIEW2_ARGUMENTS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";

/// The arguments the windows' WebView2 starts with when `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`
/// holds some: wry's own, then those.
///
/// WebView2 reads that variable only when the app passes no arguments of its own, and wry always
/// passes some, so on its own the variable did nothing: the Windows end-to-end specs asked for
/// `--remote-debugging-port` through it, as Playwright's WebView2 guide does, and the port never
/// opened. Every window gets the same arguments, since WebView2 refuses a second set for the same
/// data directory. `None` leaves wry's arguments to wry.
#[cfg_attr(not(windows), allow(dead_code))]
fn webview2_arguments(asked: Option<&str>) -> Option<String> {
    let asked = asked.map(str::trim).filter(|asked| !asked.is_empty())?;
    Some(format!("{WRY_WEBVIEW2_ARGUMENTS} {asked}"))
}

/// What every window shares: the bridge, the title from the page, no windows of its own, and
/// a show once loaded. `loaded` is told about every finished main-frame load.
fn builder<'a>(
    app: &'a AppHandle,
    label: &'a str,
    path: String,
    colours: (&str, &str),
    loaded: impl Fn(&WebviewWindow) + Send + Sync + 'static,
) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    let opener = app.clone();
    let navigator = app.clone();
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(path.into()));
    #[cfg(windows)]
    let builder = match webview2_arguments(
        std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
            .ok()
            .as_deref(),
    ) {
        Some(arguments) => builder.additional_browser_args(&arguments),
        None => builder,
    };
    builder
        .title("EO")
        .visible(false)
        .initialization_script(bridge_script(label, colours))
        .on_new_window(move |url, _features| {
            let _ = opener.opener().open_url(url.as_str(), None::<&str>);
            NewWindowResponse::Deny
        })
        .on_navigation(move |url| {
            if is_app_url(url) {
                return true;
            }
            if matches!(url.scheme(), "http" | "https" | "mailto") {
                let _ = navigator.opener().open_url(url.as_str(), None::<&str>);
            }
            false
        })
        .on_document_title_changed(|window, title| {
            if !title.is_empty() {
                let _ = window.set_title(&title);
            }
        })
        .on_page_load(move |window, payload| {
            if payload.event() == PageLoadEvent::Finished {
                let _ = window.show();
                loaded(&window);
            }
        })
}

/// The main window. `loaded` is told when EO's page has really loaded, and not when an error page
/// finishes after a failure `recovery` has heard of (recovery.rs).
pub fn create_main(
    app: &AppHandle,
    colours: (&str, &str),
    recovery: Arc<MainRecovery>,
    loaded: impl Fn(&WebviewWindow) + Send + Sync + 'static,
) -> tauri::Result<WebviewWindow> {
    let counted = Arc::clone(&recovery);
    let loaded = move |window: &WebviewWindow| {
        if counted.counts_as_loaded() {
            loaded(window);
        }
    };
    let window =
        builder(app, MAIN, app_path(None, None), colours, loaded).inner_size(1100.0, 720.0);
    #[cfg(target_os = "macos")]
    let window = window
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(LogicalPosition::new(18.0, 10.0));
    #[cfg(not(target_os = "macos"))]
    let window = window
        .decorations(false)
        .min_inner_size(MAIN_MIN_WIDTH, 1.0);
    let window = window.build()?;
    recovery.hook(&window);
    show_soon(&window);
    open_devtools_at_launch(&window);
    Ok(window)
}

/// `EO_DEVTOOLS=1` opens the inspector as the main window opens, in a build that is not
/// packaged, detached where the platform lets it be chosen, so it never takes space from the app
/// it is inspecting (Electron's `openDevTools({ mode: "detach" })`).
fn open_devtools_at_launch(window: &WebviewWindow) {
    let unpackaged = eo_core::resources::bundle().is_none();
    if !unpackaged || std::env::var("EO_DEVTOOLS").ok().as_deref() != Some("1") {
        return;
    }
    window.open_devtools();
    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::{WebInspectorExt, WebViewExt};
        let _ = window.with_webview(|webview| {
            if let Some(inspector) = webview.inner().inspector() {
                inspector.detach();
            }
        });
    }
}

/// Toggle Developer Tools (Electron's `toggleDevTools` role), in whichever window asked. WebView2
/// cannot say whether its inspector is open, or close it: there the shortcut opens it, or brings
/// it forward.
pub fn toggle_devtools(window: &WebviewWindow) {
    if window.is_devtools_open() {
        window.close_devtools();
    } else {
        window.open_devtools();
    }
}

/// A second window: the canvas's or the debug window's, where it last was.
pub fn create_secondary(
    app: &AppHandle,
    label: &str,
    path: String,
    title: &str,
    sizes: &Sizes,
    saved: Option<Bounds>,
    work_areas: &[bounds::WorkArea],
) -> tauri::Result<WebviewWindow> {
    let placed = saved.map(|saved| bounds::fit_onto_available_display(saved, work_areas));
    let (width, height) = placed.map_or(sizes.default, |placed| (placed.width, placed.height));
    let mut window = builder(app, label, path, DEFAULT_TITLE_BAR, |_| {})
        .title(title)
        .inner_size(width, height)
        .min_inner_size(sizes.min.0, sizes.min.1);
    if let Some(placed) = placed {
        window = window.position(placed.x, placed.y);
    }
    let window = window.build()?;
    fit_outer_size(&window, (width, height), sizes.min);
    show_soon(&window);
    Ok(window)
}

/// Electron's sizes are outer bounds, frame included, and the frame is only known once the
/// window manager has framed the window: then the content is made smaller by it, so the outer
/// size is the one saved, and a size saved by either app reopens as the same window.
fn fit_outer_size(window: &WebviewWindow, outer: (f64, f64), min: (f64, f64)) {
    let window = window.clone();
    tauri::async_runtime::spawn(async move {
        for _ in 0..40 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let (Ok(frame), Ok(content), Ok(scale)) = (
                window.outer_size(),
                window.inner_size(),
                window.scale_factor(),
            ) else {
                return;
            };
            if frame.width == 0 || window.is_visible().ok() != Some(true) {
                continue;
            }
            let frame_width = f64::from(frame.width.saturating_sub(content.width)) / scale;
            let frame_height = f64::from(frame.height.saturating_sub(content.height)) / scale;
            if frame_width > 0.0 || frame_height > 0.0 {
                let _ = window.set_size(LogicalSize::new(
                    (outer.0 - frame_width).max(min.0),
                    (outer.1 - frame_height).max(min.1),
                ));
            }
            return;
        }
    });
}

/// Shows a window whose page has not said it loaded after a few seconds, as Electron's
/// `ready-to-show` shows a window whatever its page did, rather than leave it hidden.
fn show_soon(window: &WebviewWindow) {
    let window = window.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        if window.is_visible().ok() == Some(false) {
            let _ = window.show();
        }
    });
}

/// A window's outer bounds in logical pixels, when it is in its normal state: what
/// `getNormalBounds()` would answer, and so what is saved.
pub fn normal_bounds(window: &WebviewWindow) -> Option<Bounds> {
    let ordinary = !window.is_maximized().unwrap_or(false)
        && !window.is_minimized().unwrap_or(false)
        && !window.is_fullscreen().unwrap_or(false);
    if !ordinary {
        return None;
    }
    let scale = window.scale_factor().ok()?;
    let position = window.outer_position().ok()?.to_logical::<f64>(scale);
    let size = window.outer_size().ok()?.to_logical::<f64>(scale);
    // Not framed yet: there is nothing to remember.
    if size.width < 1.0 || size.height < 1.0 {
        return None;
    }
    Some(Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    })
}

/// Every display's work area, in logical pixels.
pub fn work_areas(app: &AppHandle) -> Vec<bounds::WorkArea> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|monitor| {
            let scale = monitor.scale_factor();
            let area = monitor.work_area();
            let position = area.position.to_logical::<f64>(scale);
            let size = area.size.to_logical::<f64>(scale);
            Bounds {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            }
        })
        .collect()
}

/// Raises a window that exists: restored, shown and focused.
pub fn raise(window: &WebviewWindow) {
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let _ = window.show();
    let _ = window.set_focus();
}

pub fn bounds_path(user_data: &Path, label: &str) -> Option<std::path::PathBuf> {
    match label {
        CANVAS => Some(bounds::canvas_bounds_path(user_data)),
        DEBUG => Some(bounds::debug_bounds_path(user_data)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webview2_arguments_keep_wrys_and_add_what_was_asked() {
        assert_eq!(
            webview2_arguments(Some(" --remote-debugging-port=9222 ")).as_deref(),
            Some(
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
                 --autoplay-policy=no-user-gesture-required --remote-debugging-port=9222"
            )
        );
        assert_eq!(webview2_arguments(None), None);
        assert_eq!(webview2_arguments(Some("  ")), None);
    }

    #[test]
    fn windows_load_the_page_electron_loads() {
        assert_eq!(app_path(None, None), "index.html");
        assert_eq!(
            app_path(Some("window=canvas"), Some("/items/42")),
            "index.html?window=canvas#/items/42"
        );
        assert_eq!(
            app_path(Some("window=debug"), Some("/")),
            "index.html?window=debug#/"
        );
    }

    #[test]
    fn only_the_apps_own_page_stays_in_the_window() {
        let url = |text: &str| Url::parse(text).expect("a url");
        assert!(is_app_url(&url("tauri://localhost/index.html#/board")));
        assert!(is_app_url(&url("http://tauri.localhost/index.html")));
        assert!(!is_app_url(&url("https://example.com/")));
        assert!(!is_app_url(&url("tauri://elsewhere/")));
        assert!(!is_app_url(&url("file:///etc/passwd")));
    }

    #[test]
    fn only_the_main_window_gets_chrome() {
        let canvas = bridge_config(CANVAS, DEFAULT_TITLE_BAR, &ButtonLayout::default());
        assert_eq!(canvas["chrome"], serde_json::Value::Null);
        assert_eq!(canvas["window"], "canvas");
        let main = bridge_config(MAIN, ("#000000", "#ffffff"), &ButtonLayout::default());
        assert_eq!(main["chrome"]["color"], "#000000");
        #[cfg(target_os = "linux")]
        assert_eq!(
            main["chrome"]["controls"],
            json!({
                "platform": "linux",
                "height": 51,
                "buttonWidth": 32,
                "leading": [],
                "trailing": ["minimize", "maximize", "close"],
            })
        );
        #[cfg(target_os = "linux")]
        assert_eq!(
            bridge_config(
                MAIN,
                DEFAULT_TITLE_BAR,
                &ButtonLayout::parse("close,minimize:maximize")
            )["chrome"]["controls"]["leading"],
            json!(["close", "minimize"])
        );
    }

    #[test]
    fn every_window_toggles_the_inspector_on_electrons_accelerator() {
        for label in [MAIN, CANVAS, DEBUG] {
            let devtools =
                &bridge_config(label, DEFAULT_TITLE_BAR, &ButtonLayout::default())["devtools"];
            assert_eq!(devtools["key"], "i");
            if cfg!(target_os = "macos") {
                assert_eq!(
                    (devtools["alt"].as_bool(), devtools["meta"].as_bool()),
                    (Some(true), Some(true))
                );
            } else {
                assert_eq!(
                    (devtools["ctrl"].as_bool(), devtools["shift"].as_bool()),
                    (Some(true), Some(true))
                );
            }
        }
    }

    #[test]
    fn the_button_layout_is_read_as_chromium_reads_it() {
        assert_eq!(
            ButtonLayout::parse("appmenu:close"),
            ButtonLayout {
                leading: vec![],
                trailing: vec!["close"]
            }
        );
        assert_eq!(
            ButtonLayout::parse("close,minimize:maximize"),
            ButtonLayout {
                leading: vec!["close", "minimize"],
                trailing: vec!["maximize"]
            }
        );
        assert_eq!(
            ButtonLayout::parse("menu:minimize,maximize,close"),
            ButtonLayout::default()
        );
        // No colon: every name is at the leading end.
        assert_eq!(
            ButtonLayout::parse("close"),
            ButtonLayout {
                leading: vec!["close"],
                trailing: vec![]
            }
        );
        assert_eq!(
            ButtonLayout::parse(""),
            ButtonLayout {
                leading: vec![],
                trailing: vec![]
            }
        );
        assert_eq!(
            ButtonLayout::parse(" icon , close : spacer,minimize "),
            ButtonLayout {
                leading: vec!["close"],
                trailing: vec!["minimize"]
            }
        );
    }

    #[test]
    fn the_bridge_script_carries_its_config() {
        let script = bridge_script(DEBUG, DEFAULT_TITLE_BAR);
        assert!(!script.contains("__EO_SHELL_CONFIG__"));
        assert!(script.contains(r#"{"window":"debug","chrome":null,"devtools":{"#));
    }

    #[test]
    fn the_page_is_told_the_shells_versions() {
        let versions = versions();
        assert_eq!(versions["tauri"], tauri::VERSION);
        assert!(
            versions
                .as_object()
                .expect("an object")
                .values()
                .all(|version| version.as_str().is_some_and(|text| !text.is_empty()))
        );
    }
}
