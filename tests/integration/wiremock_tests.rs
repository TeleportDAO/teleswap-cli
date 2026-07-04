//! Wiremock-based integration tests.
//!
//! Every test runs against local mock servers — no live endpoint is ever
//! contacted, no real key is used, and nothing is broadcast anywhere.
//! Fixtures under `tests/fixtures/` were captured once from the real API
//! and pinned.

use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use teleswap_cli::config::{SecretValue, TeleswapConfig};
use teleswap_cli::output::OutputFormat;
use teleswap_cli::wallet::KeyFlags;
use teleswap_cli::{AppContext, Command, QuoteCommand, execute_command};

use super::fixture;

/// Test-vector mnemonic (BIP39 reference vector, publicly known).
const TEST_MNEMONIC: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
/// Hardhat/Foundry well-known throwaway EVM key #0.
const TEST_EVM_KEY: &str = "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";

fn ctx(api_url: &str) -> AppContext {
    AppContext {
        format: OutputFormat::Json,
        verbose: false,
        testnet: false,
        api_url: api_url.trim_end_matches('/').to_string(),
        btc_api_url: "http://127.0.0.1:1".into(), // unroutable unless overridden
        btc_fallback_url: None,
        rpc_url: None,
        third_party_id: None,
        yes: true,
        timeout_secs: 10,
        key_flags: KeyFlags::default(),
        config: TeleswapConfig::default(),
        mcp_mode: false,
    }
}

fn btc_key_flags() -> KeyFlags {
    KeyFlags {
        btc_mnemonic: Some(SecretValue::new(TEST_MNEMONIC.into())),
        ..Default::default()
    }
}

fn evm_key_flags() -> KeyFlags {
    KeyFlags {
        evm_key: Some(SecretValue::new(TEST_EVM_KEY.into())),
        ..Default::default()
    }
}

async fn mount_network_and_tokens(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/v1/general/network-and-tokens"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("networks_and_tokens")))
        .mount(server)
        .await;
}

// ---------------------------------------------------------------------------
// Public data commands
// ---------------------------------------------------------------------------

#[tokio::test]
async fn networks_command_parses_live_fixture() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    let out = execute_command(&ctx(&server.uri()), Command::Networks)
        .await
        .unwrap();
    let names: Vec<String> = out.rows.iter().map(|r| r[0].clone()).collect();
    assert!(names.contains(&"bitcoin".to_string()));
    assert!(names.contains(&"polygon".to_string()));
    assert!(names.contains(&"ethereum".to_string()));
    // Classification column comes from vendored assets.
    let polygon = out.rows.iter().find(|r| r[0] == "polygon").unwrap();
    assert_eq!(polygon[3], "base");
    let ethereum = out.rows.iter().find(|r| r[0] == "ethereum").unwrap();
    assert_eq!(ethereum[3], "cross-chain");
}

#[tokio::test]
async fn tokens_command_lists_polygon_tokens() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::Tokens {
            network: Some("polygon".into()),
        },
    )
    .await
    .unwrap();
    let symbols: Vec<&str> = out.rows.iter().map(|r| r[1].as_str()).collect();
    assert!(symbols.contains(&"USDT"));
    assert!(symbols.contains(&"TELEBTC"));
    let usdt = out.rows.iter().find(|r| r[1] == "USDT").unwrap();
    assert_eq!(usdt[4], "6");
    assert!(usdt[5].starts_with('$'));
}

#[tokio::test]
async fn price_command_defaults_to_btc() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    let out = execute_command(&ctx(&server.uri()), Command::Price { symbols: vec![] })
        .await
        .unwrap();
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.rows[0][0], "BTC");
    assert!(out.rows[0][2].starts_with('$'));
}

#[tokio::test]
async fn quote_wrap_sends_expected_body_and_parses_fees() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/wrap-and-swap-estimate"))
        .and(body_partial_json(json!({
            "amountBTC": "0.001",
            "networkName": "polygon",
            "outputToken": "0x3c499c542cEF5E3811e1192ce70d8cC03d5c3359",
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("wrap_estimate_polygon_usdc")),
        )
        .expect(1)
        .mount(&server)
        .await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::Quote {
            cmd: QuoteCommand::Wrap {
                amount: "0.001".into(),
                to: "polygon".into(),
                token: Some("USDC".into()),
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(out.data["teleswapFee"]["totalFeeBTC"], "0.00000135");
    // 62439763 units at 6 decimals.
    assert_eq!(out.data["cli"]["outputAmountFormatted"], "62.439763");
    let fee_row = out.rows.iter().find(|r| r[0] == "Fee: TOTAL").unwrap();
    assert_eq!(fee_row[1], "0.00000135 BTC");
}

#[tokio::test]
async fn quote_wrap_forwards_third_party_id() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/wrap-and-swap-estimate"))
        .and(body_partial_json(json!({"thirdPartyId": 42})))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("wrap_estimate_polygon_native")),
        )
        .expect(1)
        .mount(&server)
        .await;
    let mut c = ctx(&server.uri());
    c.third_party_id = Some(42);
    execute_command(
        &c,
        Command::Quote {
            cmd: QuoteCommand::Wrap {
                amount: "0.001".into(),
                to: "polygon".into(),
                token: None,
            },
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn quote_wrap_rejects_amount_below_minimum() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/wrap-and-swap-estimate"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("wrap_estimate_polygon_native")),
        )
        .mount(&server)
        .await;
    // Fixture minimum is 0.00003 BTC; ask for less.
    let err = execute_command(
        &ctx(&server.uri()),
        Command::Quote {
            cmd: QuoteCommand::Wrap {
                amount: "0.00001".into(),
                to: "polygon".into(),
                token: None,
            },
        },
    )
    .await
    .unwrap_err();
    assert!(
        err.to_string().contains("below the protocol minimum"),
        "{err}"
    );
    assert_eq!(err.exit_code(), 2);
}

#[tokio::test]
async fn quote_unwrap_converts_amount_to_smallest_units() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/swap-and-unwrap-estimate"))
        .and(body_partial_json(json!({
            "exchangeInfo": {
                "inputToken": "0xc2132D05D31c914a87C6611C10748AEb04B58e8F",
                "inputAmount": "100000000",
                "isFixedToken": true,
            },
            "networkName": "polygon",
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("unwrap_estimate_polygon_usdt")),
        )
        .expect(1)
        .mount(&server)
        .await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::Quote {
            cmd: QuoteCommand::Unwrap {
                amount: "100".into(), // 100 USDT = 100000000 units (6 dp)
                from: "polygon".into(),
                token: Some("USDT".into()),
                raw: false,
                fixed_output: false,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(out.data["outputAmountBTC"], "0.00159552");
}

#[tokio::test]
async fn quote_unwrap_ton_uses_ton_endpoint() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/swap-and-unwrap-estimate-ton"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("unwrap_estimate_ton")))
        .expect(1)
        .mount(&server)
        .await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::Quote {
            cmd: QuoteCommand::Unwrap {
                amount: "100".into(),
                from: "ton".into(),
                token: None,
                raw: false,
                fixed_output: false,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(out.data["outputAmountBTC"], "0.00264396");
}

#[tokio::test]
async fn history_uses_comma_separated_addresses() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/teleswap/requests"))
        .and(query_param(
            "userAddresses",
            "0x9Ba93c495BECaCb63fc2B9cDBB6e8A2208A13663,bc1q8w8z4uzxedakt3e7a8jkjp0p4eyu4qrmwe5nqh",
        ))
        .and(query_param("filter", "all"))
        .and(query_param("limit", "3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("history_evm")))
        .expect(1)
        .mount(&server)
        .await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::History {
            addresses: vec![
                "0x9Ba93c495BECaCb63fc2B9cDBB6e8A2208A13663".into(),
                "bc1q8w8z4uzxedakt3e7a8jkjp0p4eyu4qrmwe5nqh".into(),
            ],
            request_type: None,
            network: None,
            filter: Some("all".into()),
            token_type: None,
            from_date: None,
            to_date: None,
            limit: Some(3),
            offset: None,
            order: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.rows[0][1], "WrapAndSwap");
    assert_eq!(out.data["total"], 1);
}

#[tokio::test]
async fn history_converts_dates_to_iso() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/teleswap/requests"))
        .and(query_param("createdAtAfter", "2026-07-01T00:00:00.000Z"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("history_evm")))
        .expect(1)
        .mount(&server)
        .await;
    execute_command(
        &ctx(&server.uri()),
        Command::History {
            addresses: vec!["0x9Ba93c495BECaCb63fc2B9cDBB6e8A2208A13663".into()],
            request_type: None,
            network: None,
            filter: None,
            token_type: None,
            from_date: Some("2026-07-01".into()),
            to_date: None,
            limit: None,
            offset: None,
            order: None,
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn status_renders_done_request_with_explorers() {
    let server = MockServer::start().await;
    let txid = "7f9af920f0b56c3a39fdce88e7fcf6d02b6128e4044a1417394a9ccf6153da8e";
    Mock::given(method("GET"))
        .and(path(format!("/v2/teleswap/requests/tx/{txid}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("request_done")))
        .mount(&server)
        .await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::Status {
            txid: txid.into(),
            watch: false,
            interval: 30,
        },
    )
    .await
    .unwrap();
    let get = |k: &str| {
        out.rows
            .iter()
            .find(|r| r[0] == k)
            .map(|r| r[1].clone())
            .unwrap_or_default()
    };
    assert_eq!(get("State"), "Done");
    assert_eq!(get("Type"), "WrapAndSwap");
    assert!(get("Source explorer").contains("mempool.space/tx/"));
    assert!(get("Target explorer").contains("etherscan.io/tx/0x6076add4"));
    // teleBTC input amount: 257922 units at 8 decimals.
    assert!(get("Input").starts_with("0.00257922"));
}

#[tokio::test]
async fn status_falls_back_to_waiting_queue() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/teleswap/requests/tx/sometx"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": null, "success": true})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/teleswap/requests/waiting/tx/sometx"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("request_by_tx")))
        .mount(&server)
        .await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::Status {
            txid: "sometx".into(),
            watch: false,
            interval: 30,
        },
    )
    .await
    .unwrap();
    assert_eq!(out.rows[0][0], "Queue");
    assert_eq!(out.data["cli"]["fromWaitingQueue"], true);
}

#[tokio::test]
async fn status_unknown_txid_is_actionable_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": null, "success": true})),
        )
        .mount(&server)
        .await;
    let err = execute_command(
        &ctx(&server.uri()),
        Command::Status {
            txid: "deadbeef".into(),
            watch: false,
            interval: 30,
        },
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("--watch"), "{err}");
}

// ---------------------------------------------------------------------------
// Envelope normalization + retry policy
// ---------------------------------------------------------------------------

#[tokio::test]
async fn bare_and_wrapped_envelopes_both_normalize() {
    let server = MockServer::start().await;
    // fee-params served bare here; the client must cope.
    Mock::given(method("GET"))
        .and(path("/v1/teleswap/utils/fee-params/polygon"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "gasPrice": "290031755163",
            "lockerPercentageFee": 0.1,
            "burnBitcoinFeeSatoshi": 900
        })))
        .mount(&server)
        .await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::Fees {
            network: "polygon".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(out.data["lockerPercentageFee"], 0.1);

    // rpc served wrapped; same client path.
    Mock::given(method("GET"))
        .and(path("/v1/utils/get-evm-networks-rpc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("evm_rpcs")))
        .mount(&server)
        .await;
    let out = execute_command(&ctx(&server.uri()), Command::Rpc)
        .await
        .unwrap();
    assert!(out.rows.iter().any(|r| r[0] == "polygon"));
}

#[tokio::test]
async fn fees_renders_ton_string_typed_fields() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/teleswap/utils/fee-params/ton"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("fee_params_ton")))
        .mount(&server)
        .await;
    let out = execute_command(
        &ctx(&server.uri()),
        Command::Fees {
            network: "ton".into(),
        },
    )
    .await
    .unwrap();
    let get = |k: &str| {
        out.rows
            .iter()
            .find(|r| r[0] == k)
            .map(|r| r[1].clone())
            .unwrap_or_default()
    };
    // TON publishes string-typed numbers and nanoton gas fees.
    assert_eq!(get("Wrap gas fee (TON)"), "0.37 TON");
    assert_eq!(get("Locker fee"), "0.15%");
    assert!(get("Unwrap Bitcoin-side fee").starts_with("500 sats"));
}

#[tokio::test]
async fn fees_unsupported_network_yields_actionable_api_error() {
    // Cross-chain networks answer 200 with a bare message body.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/teleswap/utils/fee-params/ethereum"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("fee_params_unsupported")))
        .mount(&server)
        .await;
    let err = execute_command(
        &ctx(&server.uri()),
        Command::Fees {
            network: "ethereum".into(),
        },
    )
    .await
    .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("no fee parameters for ethereum"), "{msg}");
    assert!(msg.contains("base network"), "{msg}");
    assert_eq!(err.exit_code(), 1);
}

#[tokio::test]
async fn get_retries_on_5xx_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/utils/get-evm-networks-rpc"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(2)
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/utils/get-evm-networks-rpc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("evm_rpcs")))
        .expect(1)
        .mount(&server)
        .await;
    let out = execute_command(&ctx(&server.uri()), Command::Rpc)
        .await
        .unwrap();
    assert!(!out.rows.is_empty());
}

#[tokio::test]
async fn get_gives_up_after_max_retries() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/utils/get-evm-networks-rpc"))
        .respond_with(ResponseTemplate::new(500).set_body_json(json!({"message": "boom"})))
        .expect(4) // initial + 3 retries
        .mount(&server)
        .await;
    let err = execute_command(&ctx(&server.uri()), Command::Rpc)
        .await
        .unwrap_err();
    assert!(err.retryable());
    assert_eq!(err.exit_code(), 1);
}

#[tokio::test]
async fn retry_respects_retry_after_on_429() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/utils/get-evm-networks-rpc"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "1")
                .set_body_json(json!({"message": "slow down"})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/utils/get-evm-networks-rpc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("evm_rpcs")))
        .mount(&server)
        .await;
    let started = std::time::Instant::now();
    let out = execute_command(&ctx(&server.uri()), Command::Rpc)
        .await
        .unwrap();
    assert!(!out.rows.is_empty());
    // Waited at least (most of) the Retry-After second before retrying.
    assert!(started.elapsed() >= std::time::Duration::from_millis(900));
}

#[tokio::test]
async fn api_400_maps_to_api_error_with_detail() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/wrap-and-swap-estimate"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "message": "Validation Failed",
            "code": "data_validation",
            "details": {"body": [{"message": "\"networkName\" is required"}]}
        })))
        .mount(&server)
        .await;
    let err = execute_command(
        &ctx(&server.uri()),
        Command::Quote {
            cmd: QuoteCommand::Wrap {
                amount: "0.001".into(),
                to: "polygon".into(),
                token: None,
            },
        },
    )
    .await
    .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("Validation Failed"), "{msg}");
    assert!(msg.contains("networkName"), "{msg}");
    assert!(!err.retryable());
    let envelope = err.to_json_envelope();
    assert_eq!(envelope["error"], "api");
    assert_eq!(envelope["status"], 400);
}

// ---------------------------------------------------------------------------
// Wrap flow end-to-end (mock TeleSwap + mock Bitcoin API)
// ---------------------------------------------------------------------------

struct WrapMocks {
    teleswap: MockServer,
    btc: MockServer,
    expected_txid: String,
    expected_hex: String,
}

async fn setup_wrap_mocks() -> WrapMocks {
    // Pre-compute what the correctly signed transaction looks like.
    let unsigned = fixture("wrap_unsigned_polygon");
    let psbt_b64 = unsigned["data"]["unsignedTransaction"].as_str().unwrap();
    let signer = teleswap_cli::btcwallet::BtcSigner::from_mnemonic(
        &SecretValue::new(TEST_MNEMONIC.into()),
        None,
        teleswap_cli::btcwallet::BtcAddressType::P2wpkh,
        bitcoin::Network::Bitcoin,
    )
    .unwrap();
    let mut psbt = teleswap_cli::btcwallet::psbt::parse_psbt(psbt_b64).unwrap();
    let signed = teleswap_cli::btcwallet::psbt::sign_and_finalize(&mut psbt, &signer).unwrap();

    let teleswap = MockServer::start().await;
    mount_network_and_tokens(&teleswap).await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/wrap-and-swap-estimate"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("wrap_estimate_polygon_native")),
        )
        .mount(&teleswap)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/wrap-and-swap-unsigned"))
        .and(body_partial_json(json!({
            "amountBTC": "0.001",
            "networkName": "polygon",
            "signer": {
                "addressType": "p2wpkh",
                "publicKey": "0330d54fd0dd420a6e5f8d3624f5f3482cae350f79d5f0753bf5beef9c2d91af3c",
                "address": "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
            },
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(unsigned.clone()))
        .mount(&teleswap)
        .await;

    let btc = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tx"))
        .respond_with(ResponseTemplate::new(200).set_body_string(signed.txid.clone()))
        .mount(&btc)
        .await;

    WrapMocks {
        teleswap,
        btc,
        expected_txid: signed.txid,
        expected_hex: signed.raw_hex,
    }
}

fn wrap_command(psbt_only: bool, no_broadcast: bool) -> Command {
    Command::Wrap {
        amount: "0.001".into(),
        to: "polygon".into(),
        token: None,
        recipient: Some("0x9Ba93c495BECaCb63fc2B9cDBB6e8A2208A13663".into()),
        min_output: None,
        max_slippage: None,
        fee_rate: None,
        speed: false,
        change_address: None,
        full_amount: false,
        psbt_only,
        no_broadcast,
    }
}

#[tokio::test]
async fn wrap_flow_signs_and_broadcasts_expected_hex() {
    let mocks = setup_wrap_mocks().await;
    let mut c = ctx(&mocks.teleswap.uri());
    c.btc_api_url = mocks.btc.uri();
    c.key_flags = btc_key_flags();

    let out = execute_command(&c, wrap_command(false, false))
        .await
        .unwrap();
    assert_eq!(out.data["cli"]["txid"], mocks.expected_txid.as_str());
    assert_eq!(
        out.data["cli"]["explorer_url"],
        format!("https://mempool.space/tx/{}", mocks.expected_txid).as_str()
    );
    // The exact signed bytes were broadcast.
    let reqs = mocks.btc.received_requests().await.unwrap();
    let broadcast = reqs
        .iter()
        .find(|r| r.url.path() == "/tx")
        .expect("broadcast request");
    assert_eq!(String::from_utf8_lossy(&broadcast.body), mocks.expected_hex);
    // And the API's own possibleTxId matches what local signing computed.
    assert_eq!(
        fixture("wrap_unsigned_polygon")["data"]["possibleTxId"],
        mocks.expected_txid.as_str()
    );
}

#[tokio::test]
async fn wrap_psbt_only_prints_psbt_and_never_touches_btc_api() {
    let mocks = setup_wrap_mocks().await;
    let mut c = ctx(&mocks.teleswap.uri());
    c.btc_api_url = mocks.btc.uri();
    c.key_flags = btc_key_flags();

    let out = execute_command(&c, wrap_command(true, false))
        .await
        .unwrap();
    assert_eq!(out.data["cli"]["mode"], "psbt-only");
    assert!(
        out.data["cli"]["psbt"]
            .as_str()
            .unwrap()
            .starts_with("cHNidP8")
    );
    assert!(mocks.btc.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn wrap_no_broadcast_prints_hex_and_never_touches_btc_api() {
    let mocks = setup_wrap_mocks().await;
    let mut c = ctx(&mocks.teleswap.uri());
    c.btc_api_url = mocks.btc.uri();
    c.key_flags = btc_key_flags();

    let out = execute_command(&c, wrap_command(false, true))
        .await
        .unwrap();
    assert_eq!(out.data["cli"]["mode"], "no-broadcast");
    assert_eq!(
        out.data["cli"]["rawTransaction"],
        mocks.expected_hex.as_str()
    );
    assert_eq!(out.data["cli"]["txid"], mocks.expected_txid.as_str());
    assert!(mocks.btc.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn wrap_without_btc_key_fails_with_key_error() {
    let mocks = setup_wrap_mocks().await;
    let c = ctx(&mocks.teleswap.uri()); // no keys configured
    let err = execute_command(&c, wrap_command(false, false))
        .await
        .unwrap_err();
    assert_eq!(err.exit_code(), 3);
    assert!(err.to_string().contains("TELESWAP_BTC_PRIVATE_KEY"));
}

#[tokio::test]
async fn wrap_aborts_without_confirmation_when_not_interactive() {
    let mocks = setup_wrap_mocks().await;
    let mut c = ctx(&mocks.teleswap.uri());
    c.btc_api_url = mocks.btc.uri();
    c.key_flags = btc_key_flags();
    c.yes = false; // test runner stdin is not a TTY → abort
    let err = execute_command(&c, wrap_command(false, false))
        .await
        .unwrap_err();
    assert_eq!(err.exit_code(), 4);
    assert!(mocks.btc.received_requests().await.unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// Unwrap flow (mock TeleSwap + mock JSON-RPC node)
// ---------------------------------------------------------------------------

/// Minimal JSON-RPC responder: answers by method name, echoes request ids,
/// and records raw transactions submitted via eth_sendRawTransaction.
struct JsonRpcResponder {
    sent_raw: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// Hex word returned for eth_call (the allowance probe).
    allowance_hex: String,
}

impl JsonRpcResponder {
    fn result_for(&self, request_method: &str, params: &Value) -> Value {
        match request_method {
            "eth_chainId" => json!("0x89"), // polygon
            "eth_getTransactionCount" => json!("0x5"),
            "eth_call" => json!(self.allowance_hex.clone()),
            "eth_estimateGas" => json!("0x30d40"),
            "eth_gasPrice" => json!("0x3b9aca00"),
            "eth_maxPriorityFeePerGas" => json!("0x3b9aca00"),
            "eth_feeHistory" => json!({
                "oldestBlock": "0x1",
                "baseFeePerGas": ["0x3b9aca00", "0x3b9aca00"],
                "gasUsedRatio": [0.5],
                "reward": [["0x3b9aca00"]],
            }),
            "eth_blockNumber" => json!("0x101"),
            "eth_getBlockByNumber" => json!({
                "number": "0x100", "hash": format!("0x{}", "22".repeat(32)),
                "parentHash": format!("0x{}", "11".repeat(32)),
                "sha3Uncles": format!("0x{}", "00".repeat(32)),
                "logsBloom": format!("0x{}", "00".repeat(256)),
                "transactionsRoot": format!("0x{}", "00".repeat(32)),
                "stateRoot": format!("0x{}", "00".repeat(32)),
                "receiptsRoot": format!("0x{}", "00".repeat(32)),
                "miner": "0x0000000000000000000000000000000000000000",
                "difficulty": "0x0", "totalDifficulty": "0x0",
                "extraData": "0x", "size": "0x0",
                "gasLimit": "0x1c9c380", "gasUsed": "0x0",
                "timestamp": "0x0", "transactions": [], "uncles": [],
                "baseFeePerGas": "0x3b9aca00",
            }),
            "eth_sendRawTransaction" => {
                let raw = params[0].as_str().unwrap_or_default().to_string();
                let bytes = alloy::hex::decode(raw.trim_start_matches("0x")).unwrap_or_default();
                let hash = alloy::primitives::keccak256(&bytes);
                self.sent_raw.lock().unwrap().push(raw);
                json!(format!("{hash:#x}"))
            }
            "eth_getTransactionReceipt" => {
                let hash = params[0].as_str().unwrap_or_default();
                json!({
                    "transactionHash": hash,
                    "transactionIndex": "0x0",
                    "blockHash": format!("0x{}", "22".repeat(32)),
                    "blockNumber": "0x100",
                    "from": "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266",
                    "to": "0x0009876c47f6b2f0bcb41eb9729736757486c75f",
                    "cumulativeGasUsed": "0x27100",
                    "gasUsed": "0x27100",
                    "contractAddress": null,
                    "logs": [],
                    "logsBloom": format!("0x{}", "00".repeat(256)),
                    "status": "0x1",
                    "type": "0x2",
                    "effectiveGasPrice": "0x3b9aca00",
                })
            }
            other => json!({"error": format!("unmocked method {other}")}),
        }
    }

    fn respond_one(&self, req: &Value) -> Value {
        let id = req["id"].clone();
        let request_method = req["method"].as_str().unwrap_or_default();
        let result = self.result_for(request_method, &req["params"]);
        json!({"jsonrpc": "2.0", "id": id, "result": result})
    }
}

impl Respond for JsonRpcResponder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let response = match &body {
            Value::Array(batch) => {
                Value::Array(batch.iter().map(|r| self.respond_one(r)).collect())
            }
            single => self.respond_one(single),
        };
        ResponseTemplate::new(200).set_body_json(response)
    }
}

type SentRaw = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

async fn setup_unwrap_mocks() -> (MockServer, MockServer, SentRaw) {
    let teleswap = MockServer::start().await;
    mount_network_and_tokens(&teleswap).await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/swap-and-unwrap-estimate"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("unwrap_estimate_polygon_usdt")),
        )
        .mount(&teleswap)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/swap-and-unwrap-inputs"))
        .and(body_partial_json(json!({
            "bitcoinAddress": "bc1q8w8z4uzxedakt3e7a8jkjp0p4eyu4qrmwe5nqh",
            "networkName": "polygon",
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("unwrap_inputs_polygon_usdt")),
        )
        .mount(&teleswap)
        .await;

    let sent_raw: SentRaw = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let rpc = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(JsonRpcResponder {
            sent_raw: sent_raw.clone(),
            // Unlimited allowance: no approve tx needed.
            allowance_hex: format!("0x{:064x}", u128::MAX),
        })
        .mount(&rpc)
        .await;
    (teleswap, rpc, sent_raw)
}

fn unwrap_command(inputs_only: bool) -> Command {
    Command::Unwrap {
        amount: "100".into(),
        from: "polygon".into(),
        token: Some("USDT".into()),
        btc_address: Some("bc1q8w8z4uzxedakt3e7a8jkjp0p4eyu4qrmwe5nqh".into()),
        min_btc: None,
        raw: false,
        fixed_output: false,
        inputs_only,
        no_approve: false,
        gas_limit: Some(400_000),
        max_fee_per_gas: Some(100_000_000_000),
        max_priority_fee_per_gas: Some(1_000_000_000),
    }
}

#[tokio::test]
async fn unwrap_inputs_only_needs_no_key() {
    let (teleswap, _rpc, _sent) = setup_unwrap_mocks().await;
    let c = ctx(&teleswap.uri()); // no keys at all
    let out = execute_command(&c, unwrap_command(true)).await.unwrap();
    assert_eq!(out.data["cli"]["mode"], "inputs-only");
    assert_eq!(
        out.data["cli"]["contractAddress"],
        "0x0009876C47F6b2f0BCB41eb9729736757486c75f"
    );
    assert_eq!(out.data["cli"]["method"], "swapAndUnwrap");
    assert_eq!(out.data["cli"]["params"].as_array().unwrap().len(), 9);
}

#[tokio::test]
async fn unwrap_flow_submits_correctly_encoded_transaction() {
    let (teleswap, rpc, sent) = setup_unwrap_mocks().await;
    let mut c = ctx(&teleswap.uri());
    c.rpc_url = Some(rpc.uri());
    c.key_flags = evm_key_flags();

    let out = execute_command(&c, unwrap_command(false)).await.unwrap();
    assert_eq!(out.data["cli"]["mode"], "submitted");
    assert!(
        out.data["cli"]["txHash"]
            .as_str()
            .unwrap()
            .starts_with("0x")
    );

    // Decode the actually-submitted raw transaction and verify calldata.
    let raw_list = sent.lock().unwrap().clone();
    assert_eq!(raw_list.len(), 1, "exactly one raw tx submitted");
    let bytes = alloy::hex::decode(raw_list[0].trim_start_matches("0x")).unwrap();
    use alloy::eips::eip2718::Decodable2718;
    let envelope = alloy::consensus::TxEnvelope::decode_2718(&mut bytes.as_slice()).unwrap();
    let tx = match &envelope {
        alloy::consensus::TxEnvelope::Eip1559(signed) => signed.tx(),
        other => panic!("expected EIP-1559 tx, got {other:?}"),
    };
    // Expected calldata: fixture params encoded against the vendored ABI.
    let params = fixture("unwrap_inputs_polygon_usdt")["data"]["inputs"]["params"].clone();
    let function = teleswap_cli::evm::encode::find_function(
        teleswap_cli::assets::CCBURN_ROUTER_ABI,
        "swapAndUnwrap",
        9,
    )
    .unwrap();
    let expected =
        teleswap_cli::evm::encode::encode_call(&function, params.as_array().unwrap()).unwrap();
    assert_eq!(tx.input.as_ref(), expected.as_slice());
    assert_eq!(
        format!("{:?}", tx.to.to().unwrap()).to_lowercase(),
        "0x0009876c47f6b2f0bcb41eb9729736757486c75f"
    );
    assert!(tx.value.is_zero());
    assert_eq!(tx.chain_id, 137);
    assert_eq!(tx.gas_limit, 400_000);
}

#[tokio::test]
async fn unwrap_without_evm_key_fails_with_key_error() {
    let (teleswap, _rpc, _sent) = setup_unwrap_mocks().await;
    let c = ctx(&teleswap.uri());
    let err = execute_command(&c, unwrap_command(false))
        .await
        .unwrap_err();
    assert_eq!(err.exit_code(), 3);
    assert!(err.to_string().contains("TELESWAP_EVM_PRIVATE_KEY"));
}

#[tokio::test]
async fn unwrap_no_approve_fails_when_allowance_is_short() {
    // Same TeleSwap mocks, but an RPC whose allowance probe reports zero.
    let (teleswap, _rpc, _sent) = setup_unwrap_mocks().await;
    let low_rpc = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(JsonRpcResponder {
            sent_raw: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            allowance_hex: format!("0x{:064x}", 0u64),
        })
        .mount(&low_rpc)
        .await;
    let mut c = ctx(&teleswap.uri());
    c.rpc_url = Some(low_rpc.uri());
    c.key_flags = evm_key_flags();
    let command = Command::Unwrap {
        amount: "100".into(),
        from: "polygon".into(),
        token: Some("USDT".into()),
        btc_address: Some("bc1q8w8z4uzxedakt3e7a8jkjp0p4eyu4qrmwe5nqh".into()),
        min_btc: None,
        raw: false,
        fixed_output: false,
        inputs_only: false,
        no_approve: true,
        gas_limit: Some(400_000),
        max_fee_per_gas: Some(100_000_000_000),
        max_priority_fee_per_gas: Some(1_000_000_000),
    };
    let err = execute_command(&c, command).await.unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("--no-approve"), "{msg}");
    assert!(msg.contains("allowance"), "{msg}");
    assert_eq!(err.exit_code(), 2);
}

#[tokio::test]
async fn quote_unwrap_unknown_address_requires_raw_and_then_works() {
    let server = MockServer::start().await;
    mount_network_and_tokens(&server).await;
    let unknown = "0x1111111111111111111111111111111111111111";
    // Without --raw: rejected with the --raw suggestion.
    let err = execute_command(
        &ctx(&server.uri()),
        Command::Quote {
            cmd: QuoteCommand::Unwrap {
                amount: "100".into(),
                from: "polygon".into(),
                token: Some(unknown.into()),
                raw: false,
                fixed_output: false,
            },
        },
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("--raw"), "{err}");
    // With --raw: the unknown address is forwarded to the API verbatim.
    Mock::given(method("POST"))
        .and(path("/v2/teleswap/utils/swap-and-unwrap-estimate"))
        .and(body_partial_json(json!({
            "exchangeInfo": {"inputToken": unknown, "inputAmount": "123456"}
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("unwrap_estimate_polygon_usdt")),
        )
        .expect(1)
        .mount(&server)
        .await;
    execute_command(
        &ctx(&server.uri()),
        Command::Quote {
            cmd: QuoteCommand::Unwrap {
                amount: "123456".into(),
                from: "polygon".into(),
                token: Some(unknown.into()),
                raw: true,
                fixed_output: false,
            },
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn network_errors_redact_query_strings() {
    // Unroutable API: the transport error's Display text must not carry the
    // query string (where history addresses travel), while keeping the
    // host for diagnostics.
    let mut c = ctx("http://127.0.0.1:9");
    c.timeout_secs = 2;
    let address = "0x9Ba93c495BECaCb63fc2B9cDBB6e8A2208A13663";
    let err = execute_command(
        &c,
        Command::History {
            addresses: vec![address.into()],
            request_type: None,
            network: None,
            filter: Some("all".into()),
            token_type: None,
            from_date: None,
            to_date: None,
            limit: Some(3),
            offset: None,
            order: None,
        },
    )
    .await
    .unwrap_err();
    let msg = err.to_string();
    assert!(
        !msg.contains(address) && !msg.contains("userAddresses"),
        "query string leaked into the network error: {msg}"
    );
    assert!(
        msg.contains("127.0.0.1"),
        "host missing from diagnostics: {msg}"
    );
    assert_eq!(err.exit_code(), 1);
    assert!(err.retryable());
}

// ---------------------------------------------------------------------------
// Secret-leak guard
// ---------------------------------------------------------------------------

#[tokio::test]
async fn no_key_material_ever_reaches_the_wire() {
    // Run the full wrap flow (BTC mnemonic) and unwrap flow (EVM key), then
    // scan every byte sent to every mock server for key material.
    let wrap_mocks = setup_wrap_mocks().await;
    let mut c = ctx(&wrap_mocks.teleswap.uri());
    c.btc_api_url = wrap_mocks.btc.uri();
    c.key_flags = btc_key_flags();
    execute_command(&c, wrap_command(false, false))
        .await
        .unwrap();

    let (unwrap_teleswap, rpc, _sent) = setup_unwrap_mocks().await;
    let mut c2 = ctx(&unwrap_teleswap.uri());
    c2.rpc_url = Some(rpc.uri());
    c2.key_flags = evm_key_flags();
    execute_command(&c2, unwrap_command(false)).await.unwrap();

    // Derive the exact key material the flows used, independently.
    use std::str::FromStr;
    let secp = bitcoin::secp256k1::Secp256k1::new();
    let seed = bip39::Mnemonic::parse_normalized(TEST_MNEMONIC)
        .unwrap()
        .to_seed("");
    let master = bitcoin::bip32::Xpriv::new_master(bitcoin::NetworkKind::Main, &seed).unwrap();
    let child = master
        .derive_priv(
            &secp,
            &bitcoin::bip32::DerivationPath::from_str("m/84'/0'/0'/0/0").unwrap(),
        )
        .unwrap();
    let btc_wif = bitcoin::PrivateKey::new(child.private_key, bitcoin::NetworkKind::Main).to_wif();
    let btc_key_hex = child.private_key.display_secret().to_string();

    let secrets: Vec<String> = vec![
        "abandon abandon".into(), // any mnemonic fragment
        TEST_EVM_KEY.into(),
        TEST_EVM_KEY.to_uppercase(),
        btc_wif,
        btc_key_hex,
    ];

    for server in [
        &wrap_mocks.teleswap,
        &wrap_mocks.btc,
        &unwrap_teleswap,
        &rpc,
    ] {
        for req in server.received_requests().await.unwrap() {
            let body = String::from_utf8_lossy(&req.body).to_string();
            let url = req.url.to_string();
            for secret in &secrets {
                assert!(
                    !body.contains(secret.as_str()),
                    "key material leaked in a request body to {url}"
                );
                assert!(
                    !url.contains(secret.as_str()),
                    "key material leaked in URL {url}"
                );
            }
        }
    }
}
