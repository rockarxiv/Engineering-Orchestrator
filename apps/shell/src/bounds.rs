//! Where the canvas and debug windows were, between launches (EO-383, EO-392).
//!
//! The same files the Electron app reads and writes, `<userData>/windows/canvas.json` and
//! `debug.json`, holding `{ x, y, width, height }` in logical pixels: the window's outer bounds
//! while it was last neither maximised, minimised nor full screen (Electron's
//! `getNormalBounds()`). Ported from `apps/desktop/src/main/platform/electron.ts`
//! (`readSavedBounds`, `fitOntoAvailableDisplay`), with its tests.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A display's usable area, in the same logical coordinates.
pub type WorkArea = Bounds;

pub fn canvas_bounds_path(user_data: &Path) -> PathBuf {
    user_data.join("windows").join("canvas.json")
}

pub fn debug_bounds_path(user_data: &Path) -> PathBuf {
    user_data.join("windows").join("debug.json")
}

/// The bounds a previous run wrote, or `None` for every way that can fail: absent, unreadable,
/// not JSON, the wrong shape, numbers that are not finite, a size under one pixel.
pub fn read_saved(path: &Path) -> Option<Bounds> {
    let text = std::fs::read_to_string(path).ok()?;
    parse_saved(&text)
}

pub fn parse_saved(text: &str) -> Option<Bounds> {
    let value: Value = serde_json::from_str(text).ok()?;
    let number = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
    };
    let (x, y, width, height) = (
        number("x")?,
        number("y")?,
        number("width")?,
        number("height")?,
    );
    if width < 1.0 || height < 1.0 {
        return None;
    }
    Some(Bounds {
        x: x.round(),
        y: y.round(),
        width: width.round(),
        height: height.round(),
    })
}

/// Writes `bounds`, rounded, and says nothing when it cannot: this runs as a window closes.
pub fn write_saved(path: &Path, bounds: Bounds) {
    let rounded = serde_json::json!({
        "x": bounds.x.round() as i64,
        "y": bounds.y.round() as i64,
        "width": bounds.width.round() as i64,
        "height": bounds.height.round() as i64,
    });
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, rounded.to_string());
}

fn overlap(bounds: &Bounds, area: &WorkArea) -> f64 {
    let width = (bounds.x + bounds.width).min(area.x + area.width) - bounds.x.max(area.x);
    let height = (bounds.y + bounds.height).min(area.y + area.height) - bounds.y.max(area.y);
    if width > 0.0 && height > 0.0 {
        width * height
    } else {
        0.0
    }
}

/// Saved bounds, put somewhere a person can reach them: left alone when at least half of the
/// window is visible over all displays together, otherwise fitted into the display that shows
/// the most of it (or the first, when none does).
pub fn fit_onto_available_display(bounds: Bounds, work_areas: &[WorkArea]) -> Bounds {
    let Some(first) = work_areas.first() else {
        return bounds;
    };
    let visible: f64 = work_areas.iter().map(|area| overlap(&bounds, area)).sum();
    if visible * 2.0 >= bounds.width * bounds.height {
        return bounds;
    }
    let best = work_areas.iter().fold(first, |chosen, area| {
        if overlap(&bounds, area) > overlap(&bounds, chosen) {
            area
        } else {
            chosen
        }
    });
    let width = bounds.width.min(best.width);
    let height = bounds.height.min(best.height);
    Bounds {
        width,
        height,
        x: bounds.x.max(best.x).min(best.x + best.width - width),
        y: bounds.y.max(best.y).min(best.y + best.height - height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(x: f64, y: f64, width: f64, height: f64) -> Bounds {
        Bounds {
            x,
            y,
            width,
            height,
        }
    }

    const LAPTOP: Bounds = Bounds {
        x: 0.0,
        y: 0.0,
        width: 1440.0,
        height: 900.0,
    };
    const MONITOR: Bounds = Bounds {
        x: 1440.0,
        y: 0.0,
        width: 2560.0,
        height: 1440.0,
    };

    #[test]
    fn saved_bounds_are_read_as_electron_reads_them() {
        assert_eq!(
            parse_saved(r#"{"x":10.4,"y":20.6,"width":800,"height":600}"#),
            Some(b(10.0, 21.0, 800.0, 600.0))
        );
        assert_eq!(
            parse_saved(r#"{"x":-1200,"y":0,"width":800,"height":600}"#),
            Some(b(-1200.0, 0.0, 800.0, 600.0))
        );
        assert_eq!(parse_saved("not json"), None);
        assert_eq!(parse_saved("null"), None);
        assert_eq!(parse_saved(r#"{"x":0,"y":0,"width":800}"#), None);
        assert_eq!(
            parse_saved(r#"{"x":"0","y":0,"width":800,"height":600}"#),
            None
        );
        assert_eq!(parse_saved(r#"{"x":0,"y":0,"width":0,"height":600}"#), None);
        assert_eq!(
            read_saved(Path::new("/nonexistent/eo-shell/canvas.json")),
            None
        );
    }

    #[test]
    fn written_bounds_read_back() {
        let directory =
            std::env::temp_dir().join(format!("eo-shell-bounds-{}", std::process::id()));
        let path = canvas_bounds_path(&directory);
        write_saved(&path, b(12.2, 34.0, 1100.0, 760.0));
        assert_eq!(read_saved(&path), Some(b(12.0, 34.0, 1100.0, 760.0)));
        assert!(path.ends_with("windows/canvas.json"));
        assert!(debug_bounds_path(&directory).ends_with("windows/debug.json"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_window_mostly_on_screen_is_left_where_it_was() {
        let straddling = b(1000.0, 100.0, 800.0, 600.0);
        assert_eq!(
            fit_onto_available_display(straddling, &[LAPTOP, MONITOR]),
            straddling
        );
        assert_eq!(fit_onto_available_display(straddling, &[]), straddling);
    }

    #[test]
    fn a_window_on_a_monitor_that_is_gone_comes_back_onto_one_that_is_there() {
        let on_monitor = b(2000.0, 200.0, 1100.0, 760.0);
        assert_eq!(
            fit_onto_available_display(on_monitor, &[LAPTOP]),
            b(340.0, 140.0, 1100.0, 760.0)
        );
    }

    #[test]
    fn a_window_larger_than_the_display_is_shrunk_onto_it() {
        assert_eq!(
            fit_onto_available_display(b(5000.0, 5000.0, 2000.0, 1200.0), &[LAPTOP]),
            LAPTOP
        );
    }

    #[test]
    fn the_display_showing_most_of_it_is_the_one_chosen() {
        let mostly_right = b(3900.0, 100.0, 800.0, 600.0);
        assert_eq!(
            fit_onto_available_display(mostly_right, &[LAPTOP, MONITOR]),
            b(3200.0, 100.0, 800.0, 600.0)
        );
    }
}
