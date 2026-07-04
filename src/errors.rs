//! Unified error types for the TeleSwap CLI.
//!
//! Every error carries a stable string category that is mirrored in
//! `agents/error-catalog.json` and used in the JSON error envelope, so
//! machine callers can branch on `error` without parsing prose.

use std::fmt;

/// Stable error categories used in JSON error envelopes and exit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCategory {
    Api,
    Network,
    Validation,
    KeyManagement,
    Bitcoin,
    Evm,
    Config,
    Aborted,
    Parse,
    Io,
}

impl fmt::Display for ErrorCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Api => "api",
            Self::Network => "network",
            Self::Validation => "validation",
            Self::KeyManagement => "key_management",
            Self::Bitcoin => "bitcoin",
            Self::Evm => "evm",
            Self::Config => "config",
            Self::Aborted => "aborted",
            Self::Parse => "parse",
            Self::Io => "io",
        };
        f.write_str(s)
    }
}

/// The primary error type for all CLI operations.
#[derive(Debug, thiserror::Error)]
pub enum TeleswapError {
    /// The TeleSwap (or Bitcoin) API returned an error response.
    #[error("{message}")]
    Api {
        message: String,
        /// HTTP status that produced the error, when known.
        status: Option<u16>,
        retryable: bool,
        suggestion: Option<String>,
    },

    /// Transport-level failure (DNS, connect, timeout, TLS).
    #[error("Network error: {0}")]
    Network(String),

    /// User input failed client-side validation.
    #[error("Validation error: {0}")]
    Validation(String),

    /// Key material missing, malformed, or inconsistent.
    #[error("Key error: {0}")]
    KeyManagement(String),

    /// Bitcoin-side failure: PSBT signing, finalizing, or broadcasting.
    #[error("Bitcoin error: {0}")]
    Bitcoin(String),

    /// EVM-side failure: RPC, gas estimation, or transaction submission.
    #[error("EVM error: {message}")]
    Evm {
        message: String,
        /// Decoded revert reason when the node provided one.
        revert: Option<String>,
    },

    /// Configuration file problems.
    #[error("Configuration error: {0}")]
    Config(String),

    /// The user declined a confirmation prompt.
    #[error("Aborted by user")]
    Aborted,

    /// A response could not be decoded into the expected shape.
    #[error("Parse error: {0}")]
    Parse(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    Other(#[from] anyhow::Error),
}

impl TeleswapError {
    /// A plain, non-retryable API error.
    pub fn api(message: impl Into<String>) -> Self {
        Self::Api {
            message: message.into(),
            status: None,
            retryable: false,
            suggestion: None,
        }
    }

    /// Returns the stable category string for the JSON envelope.
    pub fn category(&self) -> ErrorCategory {
        match self {
            Self::Api { .. } => ErrorCategory::Api,
            Self::Network(_) => ErrorCategory::Network,
            Self::Validation(_) => ErrorCategory::Validation,
            Self::KeyManagement(_) => ErrorCategory::KeyManagement,
            Self::Bitcoin(_) => ErrorCategory::Bitcoin,
            Self::Evm { .. } => ErrorCategory::Evm,
            Self::Config(_) => ErrorCategory::Config,
            Self::Aborted => ErrorCategory::Aborted,
            Self::Parse(_) => ErrorCategory::Parse,
            Self::Io(_) => ErrorCategory::Io,
            Self::Other(_) => ErrorCategory::Api,
        }
    }

    /// Whether retrying the same call may succeed.
    pub fn retryable(&self) -> bool {
        match self {
            Self::Api { retryable, .. } => *retryable,
            Self::Network(_) => true,
            _ => false,
        }
    }

    /// Actionable next step for humans and agents, when one exists.
    pub fn suggestion(&self) -> Option<String> {
        match self {
            Self::Api { suggestion, .. } => suggestion.clone(),
            Self::Network(_) => Some(
                "Check connectivity and retry. Use --api-url / --btc-api-url / --rpc-url \
                 to point at an alternative endpoint."
                    .to_string(),
            ),
            Self::KeyManagement(_) => Some(
                "Provide a key via environment variables (TELESWAP_BTC_PRIVATE_KEY / \
                 TELESWAP_EVM_PRIVATE_KEY), flags, or `teleswap config setup`."
                    .to_string(),
            ),
            Self::Aborted => Some("Re-run with --yes to skip the confirmation prompt.".to_string()),
            _ => None,
        }
    }

    /// Process exit code contract:
    /// 0 ok, 1 API/network/on-chain, 2 usage/validation, 3 key/config, 4 aborted.
    pub fn exit_code(&self) -> i32 {
        match self.category() {
            ErrorCategory::Validation => 2,
            ErrorCategory::KeyManagement | ErrorCategory::Config => 3,
            ErrorCategory::Aborted => 4,
            _ => 1,
        }
    }

    /// Builds the JSON error envelope printed to stdout in `-o json` mode.
    pub fn to_json_envelope(&self) -> serde_json::Value {
        let mut envelope = serde_json::json!({
            "error": self.category().to_string(),
            "message": self.to_string(),
            "retryable": self.retryable(),
        });
        if let Some(s) = self.suggestion() {
            envelope["suggestion"] = serde_json::Value::String(s);
        }
        if let Self::Api {
            status: Some(code), ..
        } = self
        {
            envelope["status"] = serde_json::Value::from(*code);
        }
        if let Self::Evm {
            revert: Some(reason),
            ..
        } = self
        {
            envelope["revert"] = serde_json::Value::String(reason.clone());
        }
        envelope
    }
}

impl From<reqwest::Error> for TeleswapError {
    fn from(err: reqwest::Error) -> Self {
        Self::Network(sanitize_reqwest_error(err))
    }
}

impl From<serde_json::Error> for TeleswapError {
    fn from(err: serde_json::Error) -> Self {
        Self::Parse(err.to_string())
    }
}

impl From<toml::de::Error> for TeleswapError {
    fn from(err: toml::de::Error) -> Self {
        Self::Config(format!("TOML parse error: {err}"))
    }
}

/// reqwest errors embed the full request URL in their Display output.
/// Strip the query string (where history addresses and amounts travel)
/// before the message reaches terse error lines or JSON envelopes; the
/// scheme/host/path are kept for diagnostics.
fn sanitize_reqwest_error(err: reqwest::Error) -> String {
    let sanitized_url = err.url().map(|u| {
        let mut u = u.clone();
        u.set_query(None);
        u.set_fragment(None);
        u.to_string()
    });
    let is_timeout = err.is_timeout();
    let is_connect = err.is_connect();
    // `without_url` removes the (query-bearing) URL from the Display text.
    let base = err.without_url().to_string();
    let mut msg = match sanitized_url {
        Some(url) => format!("{base} ({url})"),
        None => base,
    };
    if is_timeout {
        msg = format!("request timed out: {msg}");
    } else if is_connect {
        msg = format!("connection failed: {msg}");
    }
    msg
}

pub type Result<T> = std::result::Result<T, TeleswapError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_have_stable_strings() {
        assert_eq!(ErrorCategory::Api.to_string(), "api");
        assert_eq!(ErrorCategory::KeyManagement.to_string(), "key_management");
        assert_eq!(ErrorCategory::Aborted.to_string(), "aborted");
        assert_eq!(ErrorCategory::Evm.to_string(), "evm");
    }

    #[test]
    fn exit_codes_follow_contract() {
        assert_eq!(TeleswapError::api("x").exit_code(), 1);
        assert_eq!(TeleswapError::Network("x".into()).exit_code(), 1);
        assert_eq!(TeleswapError::Validation("x".into()).exit_code(), 2);
        assert_eq!(TeleswapError::KeyManagement("x".into()).exit_code(), 3);
        assert_eq!(TeleswapError::Config("x".into()).exit_code(), 3);
        assert_eq!(TeleswapError::Aborted.exit_code(), 4);
        assert_eq!(
            TeleswapError::Bitcoin("broadcast failed".into()).exit_code(),
            1
        );
    }

    #[test]
    fn json_envelope_has_error_message_retryable() {
        let err = TeleswapError::Api {
            message: "rate limited".into(),
            status: Some(429),
            retryable: true,
            suggestion: Some("wait".into()),
        };
        let env = err.to_json_envelope();
        assert_eq!(env["error"], "api");
        assert_eq!(env["message"], "rate limited");
        assert_eq!(env["retryable"], true);
        assert_eq!(env["suggestion"], "wait");
        assert_eq!(env["status"], 429);
    }

    #[test]
    fn evm_envelope_includes_revert() {
        let err = TeleswapError::Evm {
            message: "execution reverted".into(),
            revert: Some("SlippageExceeded".into()),
        };
        let env = err.to_json_envelope();
        assert_eq!(env["error"], "evm");
        assert_eq!(env["revert"], "SlippageExceeded");
    }

    #[test]
    fn network_errors_are_retryable() {
        assert!(TeleswapError::Network("timeout".into()).retryable());
        assert!(!TeleswapError::Validation("bad".into()).retryable());
    }
}
