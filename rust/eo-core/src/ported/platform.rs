//! The platform's channels: what the window and the app are, which the shell knows first-hand.
//!
//! Under the TypeScript backend these are `handlers.ts`'s `app:getVersion`, `window:state` and
//! `window:titleBar`, each a call into the `Platform` (`platform/shell.ts`), which answers from
//! what the shell last reported or asks the shell back over the link. Answered here, they ask
//! the shell directly, so a window's state is never a report behind.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{check_void, ok, ready, received, refused};
use crate::router::{Answer, Request, Router};

/// What these channels need of the shell.
pub trait Platform: Send + Sync {
    /// `platform.version`: the app's version, the one `hello` sends.
    fn version(&self) -> String;
    /// `platform.isFullScreen()`: whether the main window exists and is full screen.
    fn is_full_screen(&self) -> bool;
    /// `platform.setTitleBarColours()`: colours the drawn window controls, and whether it did.
    /// Never on macOS, whose traffic lights are not EO's to colour, and not without a main
    /// window; a colour that was not applied is not kept.
    fn set_title_bar_colours(&self, color: &str, symbol_color: &str) -> bool;
}

pub const CHANNELS: [&str; 3] = ["app:getVersion", "window:state", "window:titleBar"];

pub fn register(router: Router, platform: Arc<dyn Platform>) -> Router {
    let version = Arc::clone(&platform);
    let state = Arc::clone(&platform);
    router
        .with("app:getVersion", move |request: Request| -> Answer {
            ready(match check_void(request.payload.as_ref()) {
                Ok(()) => ok(json!({ "version": version.version() })),
                Err(issues) => refused(&request.channel, issues),
            })
        })
        .with("window:state", move |request: Request| -> Answer {
            ready(match check_void(request.payload.as_ref()) {
                Ok(()) => ok(json!({ "fullScreen": state.is_full_screen() })),
                Err(issues) => refused(&request.channel, issues),
            })
        })
        .with("window:titleBar", move |request: Request| -> Answer {
            ready(match title_bar(request.payload.as_ref()) {
                Ok((color, symbol_color)) => ok(json!({
                    "applied": platform.set_title_bar_colours(&color, &symbol_color)
                })),
                Err(issues) => refused(&request.channel, issues),
            })
        })
}

/// `z.object({ color, symbolColor })`, each `z.string().regex(/^#[0-9a-f]{6}$/i)`. Unknown keys
/// are dropped, as `z.object` drops them; the issues come in the shape's key order.
fn title_bar(payload: Option<&Value>) -> Result<(String, String), Vec<String>> {
    let Some(Value::Object(fields)) = payload else {
        return Err(vec![format!(
            "Invalid input: expected object, received {}",
            received(payload)
        )]);
    };
    let mut issues = Vec::new();
    let mut colour = |key: &str| match fields.get(key) {
        Some(Value::String(value)) if is_hex_colour(value) => Some(value.clone()),
        Some(Value::String(_)) => {
            issues.push("Invalid string: must match pattern /^#[0-9a-f]{6}$/i".to_owned());
            None
        }
        other => {
            issues.push(format!(
                "Invalid input: expected string, received {}",
                received(other)
            ));
            None
        }
    };
    let color = colour("color");
    let symbol_color = colour("symbolColor");
    match (color, symbol_color) {
        (Some(color), Some(symbol_color)) if issues.is_empty() => Ok((color, symbol_color)),
        _ => Err(issues),
    }
}

/// `/^#[0-9a-f]{6}$/i`: without the `u` flag, `i` folds only ASCII into this class, and `$`
/// does not match before a final newline as it would in some other engines.
fn is_hex_colour(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_a_hash_and_six_hex_digits_in_either_case() {
        for good in ["#000000", "#abcdef", "#ABCDEF", "#1a2B3c"] {
            assert!(is_hex_colour(good), "{good}");
        }
        for bad in [
            "000000",
            "#00000",
            "#0000000",
            "#00000g",
            "#000000\n",
            "＃000000",
            "#ａbcdef",
        ] {
            assert!(!is_hex_colour(bad), "{bad}");
        }
    }
}
