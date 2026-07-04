//! Bitcoin HTTP API client (mempool.space-compatible, blockstream fallback).
//!
//! Used for: broadcasting signed transactions, address balances, and fee
//! estimates. Broadcast retries are safe — rebroadcasting an identical raw
//! transaction yields the same txid (or an "already in mempool" error we
//! treat as success).

use std::time::Duration;

use serde_json::{Value, json};

use crate::errors::{Result, TeleswapError};
use crate::output::verbose;

pub const MAINNET_BTC_API_URL: &str = "https://mempool.space/api";
pub const TESTNET_BTC_API_URL: &str = "https://mempool.space/testnet/api";
pub const MAINNET_BTC_FALLBACK_URL: &str = "https://blockstream.info/api";
pub const TESTNET_BTC_FALLBACK_URL: &str = "https://blockstream.info/testnet/api";

pub struct BitcoinClient {
    http: reqwest::Client,
    base_url: String,
    /// Secondary API tried when the primary fails at the transport level.
    fallback_url: Option<String>,
    verbose: bool,
}

impl BitcoinClient {
    pub fn new(
        base_url: &str,
        fallback_url: Option<&str>,
        timeout_secs: u64,
        verbose: bool,
    ) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .user_agent(format!("teleswap-cli/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| TeleswapError::Network(format!("failed to build HTTP client: {e}")))?;
        Ok(Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            fallback_url: fallback_url.map(|u| u.trim_end_matches('/').to_string()),
            verbose,
        })
    }

    /// GET `{base}/address/{addr}` → balance summary (mempool.space shape).
    pub async fn address_stats(&self, address: &str) -> Result<Value> {
        self.get_json(&format!("/address/{address}")).await
    }

    async fn get_json(&self, path: &str) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        verbose(self.verbose, &format!("→ GET {url}"));
        let resp = self.http.get(&url).send().await?;
        let status = resp.status();
        verbose(self.verbose, &format!("← {status}"));
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(TeleswapError::Bitcoin(format!(
                "Bitcoin API error ({status}): {}",
                text.trim()
            )));
        }
        serde_json::from_str(&text)
            .map_err(|e| TeleswapError::Parse(format!("invalid JSON from Bitcoin API: {e}")))
    }

    /// POST `{base}/tx` with raw hex body → txid.
    ///
    /// Idempotent by construction: the transaction is fully signed, so a
    /// rebroadcast yields the same txid. An "already in mempool / already
    /// known" rejection is therefore treated as success (using the
    /// locally-computed `expected_txid`), and a failure on the primary
    /// endpoint is retried on the fallback endpoint.
    pub async fn broadcast(&self, raw_tx_hex: &str, expected_txid: &str) -> Result<String> {
        match self
            .broadcast_to(&self.base_url, raw_tx_hex, expected_txid)
            .await
        {
            Ok(txid) => Ok(txid),
            Err(primary_err) => {
                let Some(ref fallback) = self.fallback_url else {
                    return Err(primary_err);
                };
                verbose(
                    self.verbose,
                    &format!("primary broadcast failed ({primary_err}); trying {fallback}"),
                );
                self.broadcast_to(fallback, raw_tx_hex, expected_txid)
                    .await
                    .map_err(|fallback_err| {
                        TeleswapError::Bitcoin(format!(
                            "broadcast failed on both endpoints — primary: {primary_err}; \
                             fallback: {fallback_err}"
                        ))
                    })
            }
        }
    }

    async fn broadcast_to(
        &self,
        base: &str,
        raw_tx_hex: &str,
        expected_txid: &str,
    ) -> Result<String> {
        let url = format!("{base}/tx");
        verbose(
            self.verbose,
            &format!("→ POST {url} (raw tx, {} bytes hex)", raw_tx_hex.len()),
        );
        let resp = self
            .http
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "text/plain")
            .body(raw_tx_hex.to_string())
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        verbose(self.verbose, &format!("← {status}"));
        if status.is_success() {
            let txid = text.trim().to_string();
            if txid.len() == 64 && txid.chars().all(|c| c.is_ascii_hexdigit()) {
                return Ok(txid);
            }
            return Err(TeleswapError::Bitcoin(format!(
                "unexpected broadcast response: {txid}"
            )));
        }
        if is_already_known(&text) {
            verbose(
                self.verbose,
                "node reports the transaction as already known — treating as success",
            );
            return Ok(expected_txid.to_string());
        }
        Err(TeleswapError::Bitcoin(format!(
            "broadcast rejected ({status}): {}",
            text.trim()
        )))
    }
}

/// Node/mempool phrases meaning "this exact transaction is already there".
fn is_already_known(body: &str) -> bool {
    let lower = body.to_lowercase();
    [
        "txn-already-in-mempool",
        "txn-already-known",
        "already in block chain",
        "already known",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Compute confirmed + mempool balance in sats from a mempool.space
/// `/address/{addr}` response.
pub fn balance_sats(stats: &Value) -> Option<(i64, i64)> {
    let sum = |scope: &str| -> Option<i64> {
        let s = stats.get(scope)?;
        Some(s.get("funded_txo_sum")?.as_i64()? - s.get("spent_txo_sum")?.as_i64()?)
    };
    Some((sum("chain_stats")?, sum("mempool_stats").unwrap_or(0)))
}

/// Build the JSON stats shape for tests and display fallbacks.
pub fn empty_stats(address: &str) -> Value {
    json!({
        "address": address,
        "chain_stats": {"funded_txo_sum": 0, "spent_txo_sum": 0},
        "mempool_stats": {"funded_txo_sum": 0, "spent_txo_sum": 0},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_computed_from_mempool_space_shape() {
        let stats = json!({
            "chain_stats": {"funded_txo_sum": 150_000, "spent_txo_sum": 50_000},
            "mempool_stats": {"funded_txo_sum": 10_000, "spent_txo_sum": 0},
        });
        assert_eq!(balance_sats(&stats), Some((100_000, 10_000)));
    }

    #[test]
    fn already_known_rejections_are_recognized() {
        assert!(is_already_known(
            "sendrawtransaction RPC error: {\"code\":-27,\"message\":\"Transaction already in block chain\"}"
        ));
        assert!(is_already_known("txn-already-in-mempool"));
        assert!(is_already_known("Transaction Already Known"));
        assert!(!is_already_known("min relay fee not met"));
        assert!(!is_already_known("bad-txns-inputs-missingorspent"));
    }

    #[test]
    fn balance_none_on_missing_fields() {
        assert_eq!(balance_sats(&json!({})), None);
        assert!(balance_sats(&empty_stats("bc1q")).is_some());
    }
}
