//! Typed TeleSwap REST client.
//!
//! Covers every endpoint the CLI uses. All endpoints are unauthenticated —
//! no key material is ever sent to the TeleSwap API (a wiremock test
//! asserts this). Responses arrive either wrapped (`{"data": ..., "success":
//! true}`) or bare; [`normalize_envelope`] unifies the two.
//!
//! Retry policy: GETs and pure-computation POSTs (estimates, unsigned-tx
//! building, contract-input derivation) are idempotent and retried up to 3
//! times on connect errors, timeouts, HTTP 5xx and 429 (honouring
//! `Retry-After`). Nothing here moves funds.

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::errors::{Result, TeleswapError};
use crate::output::verbose;

pub const MAINNET_API_URL: &str = "https://api.teleportdao.xyz/api";
pub const TESTNET_API_URL: &str = "https://testnet.api.teleportdao.xyz/api";

const MAX_RETRIES: u32 = 3;
const INITIAL_BACKOFF_MS: u64 = 500;

use super::models::*;

/// TeleSwap REST client.
pub struct TeleswapClient {
    http: reqwest::Client,
    base_url: String,
    third_party_id: Option<u32>,
    verbose: bool,
}

impl TeleswapClient {
    pub fn new(
        base_url: &str,
        timeout_secs: u64,
        third_party_id: Option<u32>,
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
            third_party_id,
            verbose,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// GET with retry; returns the normalized (unwrapped) JSON payload.
    pub async fn get(&self, path: &str) -> Result<Value> {
        self.request_with_retry(reqwest::Method::GET, path, None)
            .await
    }

    /// POST with retry. Only used for pure-computation endpoints, so replays
    /// are safe by construction.
    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.request_with_retry(reqwest::Method::POST, path, Some(body))
            .await
    }

    async fn request_with_retry(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        let mut attempt = 0u32;
        loop {
            verbose(self.verbose, &format!("→ {method} {url}"));
            if let Some(ref b) = body {
                // TeleSwap request bodies never contain key material (public
                // keys and addresses only), so logging them is safe; an
                // integration test enforces that invariant.
                verbose(self.verbose, &format!("  body: {b}"));
            }
            let mut req = self.http.request(method.clone(), &url);
            if let Some(ref b) = body {
                req = req.json(b);
            }
            let started = std::time::Instant::now();
            let outcome = req.send().await;
            match outcome {
                Ok(resp) => {
                    let status = resp.status();
                    verbose(
                        self.verbose,
                        &format!("← {status} ({} ms)", started.elapsed().as_millis()),
                    );
                    let retry_after = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok());
                    if (status.is_server_error() || status.as_u16() == 429) && attempt < MAX_RETRIES
                    {
                        attempt += 1;
                        let backoff_ms = retry_after
                            .map(|s| s * 1000)
                            .unwrap_or(INITIAL_BACKOFF_MS * 2u64.pow(attempt - 1));
                        verbose(
                            self.verbose,
                            &format!("retrying ({attempt}/{MAX_RETRIES}) after {backoff_ms} ms"),
                        );
                        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                        continue;
                    }
                    return handle_response(status, resp).await;
                }
                Err(e) if is_transient(&e) && attempt < MAX_RETRIES => {
                    attempt += 1;
                    let backoff_ms = INITIAL_BACKOFF_MS * 2u64.pow(attempt - 1);
                    verbose(
                        self.verbose,
                        &format!(
                            "transient error ({e}), retrying ({attempt}/{MAX_RETRIES}) after {backoff_ms} ms"
                        ),
                    );
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn with_third_party(&self, mut body: Value) -> Value {
        if let Some(id) = self.third_party_id
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert("thirdPartyId".into(), json!(id));
        }
        body
    }

    // ---- Typed endpoints -------------------------------------------------

    /// GET /v1/general/network-and-tokens
    pub async fn network_and_tokens(&self) -> Result<(NetworkAndTokens, Value)> {
        let raw = self.get("/v1/general/network-and-tokens").await?;
        Ok((from_value(&raw)?, raw))
    }

    /// GET /v1/teleswap/utils/fee-params/{network}
    pub async fn fee_params(&self, network: &str) -> Result<Value> {
        self.get(&format!(
            "/v1/teleswap/utils/fee-params/{}",
            encode(network)
        ))
        .await
    }

    /// GET /v1/utils/get-evm-networks-rpc
    pub async fn evm_rpcs(&self) -> Result<Value> {
        self.get("/v1/utils/get-evm-networks-rpc").await
    }

    /// GET /v1/proxy/get-utxo/{address}
    pub async fn utxos(&self, address: &str) -> Result<(Vec<Utxo>, Value)> {
        let raw = self
            .get(&format!("/v1/proxy/get-utxo/{}", encode(address)))
            .await?;
        Ok((from_value(&items_of(&raw))?, raw))
    }

    /// POST /v2/teleswap/utils/wrap-and-swap-estimate
    pub async fn wrap_estimate(
        &self,
        amount_btc: &str,
        network_name: &str,
        output_token: Option<&str>,
    ) -> Result<(WrapEstimate, Value)> {
        let mut body = json!({ "amountBTC": amount_btc, "networkName": network_name });
        if let Some(token) = output_token {
            body["outputToken"] = json!(token);
        }
        let raw = self
            .post(
                "/v2/teleswap/utils/wrap-and-swap-estimate",
                self.with_third_party(body),
            )
            .await?;
        Ok((from_value(&raw)?, raw))
    }

    /// POST /v2/teleswap/utils/swap-and-unwrap-estimate (and the -ton variant)
    pub async fn unwrap_estimate(
        &self,
        exchange_info: Value,
        network_name: &str,
    ) -> Result<(UnwrapEstimate, Value)> {
        let (path, body) = if network_name == "ton" {
            (
                "/v2/teleswap/utils/swap-and-unwrap-estimate-ton",
                json!({ "exchangeInfo": exchange_info }),
            )
        } else {
            (
                "/v2/teleswap/utils/swap-and-unwrap-estimate",
                json!({ "exchangeInfo": exchange_info, "networkName": network_name }),
            )
        };
        let raw = self.post(path, self.with_third_party(body)).await?;
        Ok((from_value(&raw)?, raw))
    }

    /// POST /v2/teleswap/utils/wrap-and-swap-unsigned
    #[allow(clippy::too_many_arguments)]
    pub async fn wrap_unsigned(
        &self,
        recipient_address: &str,
        amount_btc: &str,
        signer: Value,
        network_name: &str,
        output_token: Option<&str>,
        min_output_amount: Option<&str>,
        speed: Option<bool>,
        change_address: Option<&str>,
        static_fee_rate: Option<u64>,
        full_amount: Option<bool>,
    ) -> Result<(UnsignedWrapResponse, Value)> {
        let mut body = json!({
            "recipientAddress": recipient_address,
            "amountBTC": amount_btc,
            "signer": signer,
            "networkName": network_name,
        });
        let obj = body.as_object_mut().expect("body is an object");
        if let Some(token) = output_token {
            obj.insert("outputToken".into(), json!(token));
        }
        if let Some(min) = min_output_amount {
            obj.insert("minOutputAmount".into(), json!(min));
        }
        if let Some(s) = speed {
            obj.insert("speed".into(), json!(s));
        }
        if let Some(addr) = change_address {
            obj.insert("changeAddress".into(), json!(addr));
        }
        if let Some(rate) = static_fee_rate {
            obj.insert("staticFeeRate".into(), json!(rate));
        }
        if let Some(full) = full_amount {
            obj.insert("fullAmount".into(), json!(full));
        }
        let raw = self
            .post(
                "/v2/teleswap/utils/wrap-and-swap-unsigned",
                self.with_third_party(body),
            )
            .await?;
        Ok((from_value(&raw)?, raw))
    }

    /// POST /v2/teleswap/utils/swap-and-unwrap-inputs
    pub async fn unwrap_inputs(
        &self,
        exchange_info: Value,
        bitcoin_address: &str,
        network_name: &str,
        min_btc_amount: Option<&str>,
    ) -> Result<(UnwrapInputsResponse, Value)> {
        let mut body = json!({
            "exchangeInfo": exchange_info,
            "bitcoinAddress": bitcoin_address,
            "networkName": network_name,
        });
        if let Some(min) = min_btc_amount {
            body["minBtcAmount"] = json!(min);
        }
        let raw = self
            .post(
                "/v2/teleswap/utils/swap-and-unwrap-inputs",
                self.with_third_party(body),
            )
            .await?;
        Ok((from_value(&raw)?, raw))
    }

    /// GET /v2/teleswap/requests — account history.
    ///
    /// Live-API note: `userAddresses` is a comma-separated string, not the
    /// `userAddresses[]` array syntax documented elsewhere.
    #[allow(clippy::too_many_arguments)]
    pub async fn requests(
        &self,
        user_addresses: &[String],
        filter: Option<&str>,
        request_type: Option<&str>,
        network: Option<&str>,
        token_type: Option<&str>,
        created_after: Option<&str>,
        created_before: Option<&str>,
        limit: Option<u32>,
        offset: Option<u32>,
        order: Option<&str>,
    ) -> Result<(Vec<TeleportRequest>, Value)> {
        let mut params = vec![format!(
            "userAddresses={}",
            encode(&user_addresses.join(","))
        )];
        let mut push = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                params.push(format!("{k}={}", encode(&v)));
            }
        };
        push("filter", filter.map(String::from));
        push("type", request_type.map(String::from));
        push("network", network.map(String::from));
        push("tokenType", token_type.map(String::from));
        push("createdAtAfter", created_after.map(String::from));
        push("createdAtBefore", created_before.map(String::from));
        push("limit", limit.map(|v| v.to_string()));
        push("offset", offset.map(|v| v.to_string()));
        push("order", order.map(String::from));
        if let Some(id) = self.third_party_id {
            params.push(format!("thirdPartyId={id}"));
        }
        let raw = self
            .get(&format!("/v2/teleswap/requests?{}", params.join("&")))
            .await?;
        Ok((from_value(&items_of(&raw))?, raw))
    }

    /// GET /v2/teleswap/requests/tx/{txId}
    pub async fn request_by_tx(&self, tx_id: &str) -> Result<(Option<TeleportRequest>, Value)> {
        let raw = self
            .get(&format!("/v2/teleswap/requests/tx/{}", encode(tx_id)))
            .await?;
        if raw.is_null() {
            return Ok((None, raw));
        }
        Ok((Some(from_value(&raw)?), raw))
    }

    /// GET /v2/teleswap/requests/waiting/tx/{txId}
    pub async fn waiting_by_tx(&self, tx_id: &str) -> Result<(Option<TeleportRequest>, Value)> {
        let raw = self
            .get(&format!(
                "/v2/teleswap/requests/waiting/tx/{}",
                encode(tx_id)
            ))
            .await?;
        if raw.is_null() {
            return Ok((None, raw));
        }
        Ok((Some(from_value(&raw)?), raw))
    }

    /// GET /v1/teleswap/cross-chain/waiting-request/{address}
    pub async fn waiting_requests(
        &self,
        address: &str,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<Value> {
        let mut path = format!(
            "/v1/teleswap/cross-chain/waiting-request/{}",
            encode(address)
        );
        let mut sep = '?';
        if let Some(l) = limit {
            path.push_str(&format!("{sep}limit={l}"));
            sep = '&';
        }
        if let Some(o) = offset {
            path.push_str(&format!("{sep}offset={o}"));
        }
        self.get(&path).await
    }
}

/// Deserialize with a parse-category error on mismatch.
fn from_value<T: DeserializeOwned>(raw: &Value) -> Result<T> {
    serde_json::from_value(raw.clone())
        .map_err(|e| TeleswapError::Parse(format!("unexpected API response shape: {e}")))
}

/// Extract the array payload from a normalized response: either the value
/// itself or the `items` key produced when a `total` sibling was preserved.
fn items_of(raw: &Value) -> Value {
    match raw {
        Value::Array(_) => raw.clone(),
        Value::Object(map) if map.get("items").is_some_and(Value::is_array) => map["items"].clone(),
        other => other.clone(),
    }
}

/// Minimal percent-encoding for query/path components.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b',' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Unwrap `{"data": ..., "success": true, ...}` envelopes; pass bare
/// payloads through untouched.
pub fn normalize_envelope(value: Value) -> Value {
    match value {
        Value::Object(ref map) if map.contains_key("data") => {
            // Preserve siblings that carry information (`total` for paging).
            let data = map.get("data").cloned().unwrap_or(Value::Null);
            match (&data, map.get("total")) {
                (Value::Array(_), Some(total)) => {
                    json!({ "items": data, "total": total })
                }
                _ => data,
            }
        }
        other => other,
    }
}

async fn handle_response(status: reqwest::StatusCode, resp: reqwest::Response) -> Result<Value> {
    let bytes = resp.bytes().await?;
    let text = String::from_utf8_lossy(&bytes);
    if status.is_success() {
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| TeleswapError::Parse(format!("invalid JSON from API: {e}")))?;
        return Ok(normalize_envelope(value));
    }

    // Error responses: `{"message": "...", "code": "...", "details": {...}}`
    // or bare `{"message": "..."}`; Cloudflare 403s return HTML.
    let (message, code) = match serde_json::from_str::<Value>(&text) {
        Ok(v) => (
            v.get("message")
                .and_then(Value::as_str)
                .unwrap_or("request failed")
                .to_string(),
            v.get("code").and_then(Value::as_str).map(String::from),
        ),
        Err(_) => (format!("HTTP {status}"), None),
    };
    let mut message = match code {
        Some(c) => format!("{message} ({c})"),
        None => message,
    };
    // Joi validation errors carry the actionable detail in `details`.
    if let Ok(v) = serde_json::from_str::<Value>(&text)
        && let Some(detail) = first_validation_detail(&v)
    {
        message = format!("{message}: {detail}");
    }

    let suggestion = if status.as_u16() == 403 {
        Some(
            "The API edge (Cloudflare) rejected this request. Retry shortly, or point \
             --api-url at an alternative gateway if the block persists."
                .to_string(),
        )
    } else {
        None
    };
    Err(TeleswapError::Api {
        message,
        status: Some(status.as_u16()),
        retryable: status.is_server_error() || status.as_u16() == 429,
        suggestion,
    })
}

fn first_validation_detail(v: &Value) -> Option<String> {
    let details = v.get("details")?;
    for section in ["body", "query", "params"] {
        if let Some(list) = details.get(section).and_then(Value::as_array)
            && let Some(msg) = list
                .first()
                .and_then(|d| d.get("message"))
                .and_then(Value::as_str)
        {
            return Some(msg.to_string());
        }
    }
    None
}

fn is_transient(err: &reqwest::Error) -> bool {
    err.is_timeout() || err.is_connect() || err.is_request() && !err.is_builder()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_unwraps_data_success_envelope() {
        let v = json!({"data": {"a": 1}, "success": true});
        assert_eq!(normalize_envelope(v), json!({"a": 1}));
    }

    #[test]
    fn normalize_preserves_total_for_arrays() {
        let v = json!({"data": [1, 2], "total": 7, "success": true});
        assert_eq!(normalize_envelope(v), json!({"items": [1, 2], "total": 7}));
    }

    #[test]
    fn normalize_passes_bare_payloads_through() {
        let v = json!({"gasPrice": "1", "gasUsedWrap": 460000});
        assert_eq!(normalize_envelope(v.clone()), v);
        let arr = json!([1, 2, 3]);
        assert_eq!(normalize_envelope(arr.clone()), arr);
    }

    #[test]
    fn normalize_handles_null_data() {
        let v = json!({"data": null, "success": true});
        assert_eq!(normalize_envelope(v), Value::Null);
    }

    #[test]
    fn encode_escapes_reserved_chars() {
        assert_eq!(encode("a b"), "a%20b");
        assert_eq!(encode("0x9Ba9,bc1q"), "0x9Ba9,bc1q");
        assert_eq!(encode("a/b?c=d"), "a%2Fb%3Fc%3Dd");
    }

    #[test]
    fn validation_detail_extracted_from_joi_error() {
        let v = json!({
            "message": "Validation Failed",
            "details": {"body": [{"message": "\"outputToken\" is not allowed to be empty"}]}
        });
        assert_eq!(
            first_validation_detail(&v).unwrap(),
            "\"outputToken\" is not allowed to be empty"
        );
    }
}
