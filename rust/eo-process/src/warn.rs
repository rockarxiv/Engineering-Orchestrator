//! `console.warn`: where the TypeScript's `[eo] …` lines go. Standard error by default, as
//! Electron's main process writes them; a host can put its own log in its place
//! ([`set_warn_sink`]), and the differential test's binary collects them to compare.

use std::sync::{Arc, Mutex, PoisonError};

type Sink = Arc<dyn Fn(&str) + Send + Sync>;

static SINK: Mutex<Option<Sink>> = Mutex::new(None);

/// Writes `line` where warnings go.
pub fn warn(line: &str) {
    let sink = SINK.lock().unwrap_or_else(PoisonError::into_inner).clone();
    match sink {
        Some(sink) => sink(line),
        None => eprintln!("{line}"),
    }
}

/// Sends every warning to `sink` from now on; `None` puts standard error back.
pub fn set_warn_sink(sink: Option<Sink>) {
    *SINK.lock().unwrap_or_else(PoisonError::into_inner) = sink;
}
