//! JSON rendering: single-line JSON on stdout, nothing else.

use crate::errors::TeleswapError;

pub(crate) fn render_success(data: &serde_json::Value) {
    match serde_json::to_string(data) {
        Ok(s) => println!("{s}"),
        Err(e) => {
            // Should be unreachable for values we construct; degrade honestly.
            eprintln!("Error: failed to serialize output: {e}");
        }
    }
}

/// In JSON mode the error envelope goes to stdout so machine callers can
/// parse a single stream; the exit code still signals failure.
pub(crate) fn render_error(err: &TeleswapError) {
    let envelope = err.to_json_envelope();
    match serde_json::to_string(&envelope) {
        Ok(s) => println!("{s}"),
        Err(e) => eprintln!("Error: failed to serialize error envelope: {e}"),
    }
}
