//! Unified output rendering layer.
//!
//! Every command returns a [`CommandOutput`] which is rendered here based on
//! the chosen output format. In JSON mode stdout carries exactly one line of
//! JSON and nothing else; all diagnostics go to stderr.

pub(crate) mod json;
pub(crate) mod table;

use crate::errors::TeleswapError;

/// Output format selection for the CLI.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OutputFormat {
    #[default]
    Table,
    Json,
}

/// A uniform result from any command, ready for rendering.
#[derive(Debug, Clone)]
pub struct CommandOutput {
    /// JSON payload for `-o json` (raw API data plus CLI-added fields under `cli`).
    pub data: serde_json::Value,
    /// Column headers for table rendering.
    pub headers: Vec<String>,
    /// Row data for table rendering.
    pub rows: Vec<Vec<String>>,
    /// Optional lines printed after the table (hints, follow-up commands).
    pub footer: Vec<String>,
}

impl CommandOutput {
    pub fn new(data: serde_json::Value, headers: Vec<&str>, rows: Vec<Vec<String>>) -> Self {
        Self {
            data,
            headers: headers.into_iter().map(String::from).collect(),
            rows,
            footer: Vec::new(),
        }
    }

    /// Two-column Field/Value output.
    pub fn key_value(data: serde_json::Value, pairs: Vec<(&str, String)>) -> Self {
        Self {
            data,
            headers: vec!["Field".into(), "Value".into()],
            rows: pairs
                .into_iter()
                .map(|(k, v)| vec![k.to_string(), v])
                .collect(),
            footer: Vec::new(),
        }
    }

    pub fn message(msg: &str) -> Self {
        Self {
            data: serde_json::json!({ "message": msg }),
            headers: vec!["Message".into()],
            rows: vec![vec![msg.to_string()]],
            footer: Vec::new(),
        }
    }

    /// Attach footer lines (shown in table mode only).
    pub fn with_footer(mut self, lines: Vec<String>) -> Self {
        self.footer = lines;
        self
    }
}

/// Render a successful command result.
pub fn render(format: OutputFormat, output: &CommandOutput) {
    match format {
        OutputFormat::Table => table::render(output),
        OutputFormat::Json => json::render_success(&output.data),
    }
}

/// Render an error to the appropriate stream for the format.
pub fn render_error(format: OutputFormat, err: &TeleswapError) {
    match format {
        OutputFormat::Table => eprintln!("Error: {err}"),
        OutputFormat::Json => json::render_error(err),
    }
}

/// Verbose diagnostics; stderr only, never contaminates stdout.
pub fn verbose(enabled: bool, msg: &str) {
    if enabled {
        eprintln!("[verbose] {msg}");
    }
}

/// Warning line on stderr.
pub fn warn(msg: &str) {
    eprintln!("Warning: {msg}");
}
