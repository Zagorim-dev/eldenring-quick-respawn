//! Optional log sink for install paths and polling threads (never called from a hook).
//! Without a registered sink, lines are dropped.

use std::sync::OnceLock;

static SINK: OnceLock<fn(&str)> = OnceLock::new();

/// Registers the function that receives log lines (first call wins).
pub fn set_sink(f: fn(&str)) {
    let _ = SINK.set(f);
}

/// Logs one line. Not for game threads: the sink may block on file I/O.
pub fn note(msg: &str) {
    if let Some(f) = SINK.get() {
        f(msg);
    }
}
