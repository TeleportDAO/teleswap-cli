//! End-to-end CLI tests via assert_cmd.
//!
//! Every invocation runs with a scrubbed environment and an isolated HOME
//! so the developer's real config and keys can never influence results.
//! No test contacts a live endpoint: commands are either network-free or
//! pointed at unroutable/mock addresses.

use assert_cmd::Command;
use predicates::prelude::*;

/// Reference test vector mnemonic — publicly known, never funded.
const TEST_MNEMONIC: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const TEST_EVM_KEY: &str = "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";

fn cmd() -> Command {
    let mut c = Command::cargo_bin("teleswap").unwrap();
    c.env_clear();
    if let Ok(path) = std::env::var("PATH") {
        c.env("PATH", path);
    }
    c.env("HOME", "/nonexistent");
    c.env("XDG_CONFIG_HOME", "/nonexistent/xdg");
    c.env("NO_COLOR", "1");
    c
}

fn cmd_with_home(home: &std::path::Path) -> Command {
    let mut c = cmd();
    c.env("HOME", home);
    c.env("XDG_CONFIG_HOME", home.join(".config"));
    c
}

// ---------------------------------------------------------------------------
// Help / version / usage
// ---------------------------------------------------------------------------

#[test]
fn no_args_prints_branded_splash_on_stderr() {
    // Bare `teleswap` shows the welcome screen on stderr; stdout stays
    // empty so pipes/agents never receive decoration.
    let assert = cmd()
        .assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("◆ TeleSwap CLI"))
        .stderr(predicate::str::contains("Quick Start"))
        .stderr(predicate::str::contains(
            "Official Bitcoin → EVM Bridge CLI",
        ));
    if cfg!(feature = "tui") {
        assert.stderr(predicate::str::contains("$ teleswap tui"));
    }
}

#[test]
fn help_flag_works() {
    cmd()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("quote"))
        .stdout(predicate::str::contains("wrap"))
        .stdout(predicate::str::contains("unwrap"))
        .stdout(predicate::str::contains("EXAMPLES"));
}

#[test]
fn version_flag_and_command() {
    cmd()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
    cmd()
        .args(["version", "-o", "json"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"target\""));
}

#[test]
fn every_subcommand_has_help() {
    let subcommands = [
        vec!["networks"],
        vec!["tokens"],
        vec!["price"],
        vec!["quote"],
        vec!["quote", "wrap"],
        vec!["quote", "unwrap"],
        vec!["fees"],
        vec!["status"],
        vec!["history"],
        vec!["waiting"],
        vec!["utxos"],
        vec!["rpc"],
        vec!["contracts"],
        vec!["wrap"],
        vec!["unwrap"],
        vec!["wallet", "btc"],
        vec!["wallet", "evm"],
        vec!["config"],
        vec!["completions"],
        vec!["commands"],
        vec!["version"],
        #[cfg(feature = "mcp")]
        vec!["mcp"],
        #[cfg(feature = "tui")]
        vec!["tui"],
        #[cfg(feature = "shell")]
        vec!["interactive"],
    ];
    for sub in subcommands {
        let mut c = cmd();
        c.args(&sub).arg("--help");
        c.assert().success();
    }
}

#[test]
fn unknown_flag_is_usage_error_exit_2() {
    cmd()
        .args(["networks", "--definitely-not-a-flag"])
        .assert()
        .failure()
        .code(2);
}

#[test]
fn missing_required_arg_exits_2() {
    cmd().args(["fees"]).assert().failure().code(2);
    cmd()
        .args(["quote", "wrap", "--amount", "0.1"])
        .assert()
        .failure()
        .code(2);
}

#[test]
fn conflicting_key_sources_exit_2() {
    cmd()
        .args([
            "wallet",
            "evm",
            "address",
            "--evm-key",
            TEST_EVM_KEY,
            "--evm-key-stdin",
        ])
        .assert()
        .failure()
        .code(2);
}

// ---------------------------------------------------------------------------
// Validation (client-side, no network)
// ---------------------------------------------------------------------------

#[test]
fn invalid_btc_address_exits_2() {
    cmd()
        .args(["utxos", "notanaddress"])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("invalid Bitcoin address"));
}

#[test]
fn network_mismatched_address_fails_validation() {
    // Mainnet address under --testnet must hard-fail.
    cmd()
        .args([
            "utxos",
            "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
            "--testnet",
        ])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("not valid for"));
}

#[test]
fn invalid_amount_exits_2() {
    cmd()
        .args(["quote", "wrap", "--amount", "abc", "--to", "polygon"])
        .assert()
        .failure()
        .code(2);
    cmd()
        .args(["quote", "wrap", "--amount", "-1", "--to", "polygon"])
        .assert()
        .failure()
        .code(2);
    // 9 decimal places is finer than satoshis.
    cmd()
        .args([
            "quote",
            "wrap",
            "--amount",
            "0.000000001",
            "--to",
            "polygon",
        ])
        .assert()
        .failure()
        .code(2);
}

#[test]
fn invalid_evm_address_for_waiting_exits_2() {
    cmd()
        .args(["waiting", "0x1234"])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("invalid EVM address"));
}

// ---------------------------------------------------------------------------
// Key handling
// ---------------------------------------------------------------------------

#[test]
fn missing_key_exits_3_with_actionable_message() {
    cmd()
        .args(["wallet", "btc", "address"])
        .assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("TELESWAP_BTC_PRIVATE_KEY"));
    cmd()
        .args(["wallet", "evm", "address"])
        .assert()
        .failure()
        .code(3)
        .stderr(predicate::str::contains("TELESWAP_EVM_PRIVATE_KEY"));
}

#[test]
fn btc_address_derivation_is_offline_and_correct() {
    // Pure derivation — no network involved.
    cmd()
        .args(["wallet", "btc", "address", "--btc-mnemonic", TEST_MNEMONIC])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
        ));
    // p2pkh flavour of the same mnemonic.
    cmd()
        .args([
            "wallet",
            "btc",
            "address",
            "--btc-mnemonic",
            TEST_MNEMONIC,
            "--btc-address-type",
            "p2pkh",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "1LqBGSKuX5yYUonjxT5qGfpUsXKYYWeabA",
        ));
}

#[test]
fn evm_address_from_env_key() {
    cmd()
        .env("TELESWAP_EVM_PRIVATE_KEY", TEST_EVM_KEY)
        .args(["wallet", "evm", "address", "-o", "json"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266",
        ))
        .stdout(predicate::str::contains("environment variable"));
}

#[test]
fn evm_key_via_stdin() {
    cmd()
        .args(["wallet", "evm", "address", "--evm-key-stdin"])
        .write_stdin(format!("{TEST_EVM_KEY}\n"))
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266",
        ));
}

#[test]
fn evm_key_via_file() {
    let dir = tempfile::tempdir().unwrap();
    let key_file = dir.path().join("k.txt");
    std::fs::write(&key_file, format!("{TEST_EVM_KEY}\n")).unwrap();
    cmd()
        .args(["wallet", "evm", "address", "--evm-key-file"])
        .arg(&key_file)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266",
        ));
}

#[test]
fn raw_key_flag_warns_about_argv_exposure() {
    cmd()
        .args(["wallet", "evm", "address", "--evm-key", TEST_EVM_KEY])
        .assert()
        .success()
        .stderr(predicate::str::contains("process listings"));
}

#[test]
fn empty_env_var_is_treated_as_unset() {
    cmd()
        .env("TELESWAP_EVM_PRIVATE_KEY", "")
        .args(["wallet", "evm", "address"])
        .assert()
        .failure()
        .code(3);
}

#[test]
fn key_material_never_appears_in_output() {
    // config show with keys configured must print addresses, never keys.
    let assert = cmd()
        .env("TELESWAP_EVM_PRIVATE_KEY", TEST_EVM_KEY)
        .env("TELESWAP_BTC_MNEMONIC", TEST_MNEMONIC)
        .args(["config", "show", "-o", "json"])
        .assert()
        .success();
    let output = assert.get_output();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    for stream in [&stdout, &stderr] {
        assert!(!stream.contains("ac0974bec39a"), "EVM key leaked");
        assert!(!stream.contains("abandon abandon"), "mnemonic leaked");
    }
    assert!(stdout.contains("0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"));
    assert!(stdout.contains("bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"));
}

// ---------------------------------------------------------------------------
// JSON output contract
// ---------------------------------------------------------------------------

#[test]
fn json_mode_is_single_line_parseable_on_stdout() {
    let assert = cmd()
        .args(["contracts", "--network", "polygon", "-o", "json"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    assert_eq!(
        stdout.trim().lines().count(),
        1,
        "one line of JSON expected"
    );
    let parsed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(
        parsed["contracts"]["polygon"]["mainnet"]["ccBurnAddress"],
        "0x0009876C47F6b2f0BCB41eb9729736757486c75f"
    );
}

#[test]
fn json_error_envelope_goes_to_stdout_with_exit_1() {
    // Unroutable API → network error. Envelope on stdout for machine callers.
    let assert = cmd()
        .args([
            "networks",
            "-o",
            "json",
            "--api-url",
            "http://127.0.0.1:9",
            "--timeout",
            "2",
        ])
        .assert()
        .failure()
        .code(1);
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    let parsed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(parsed["error"], "network");
    assert_eq!(parsed["retryable"], true);
    assert!(parsed["message"].is_string());
    assert!(parsed["suggestion"].is_string());
}

#[test]
fn table_error_goes_to_stderr() {
    cmd()
        .args([
            "networks",
            "--api-url",
            "http://127.0.0.1:9",
            "--timeout",
            "2",
        ])
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("Error:"));
}

#[test]
fn non_loopback_http_api_url_is_rejected() {
    cmd()
        .args(["networks", "--api-url", "http://api.example.com"])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("loopback"));
}

// ---------------------------------------------------------------------------
// Config lifecycle
// ---------------------------------------------------------------------------

#[test]
fn config_path_set_show_roundtrip() {
    let home = tempfile::tempdir().unwrap();
    cmd_with_home(home.path())
        .args(["config", "path"])
        .assert()
        .success()
        .stdout(predicate::str::contains("teleswap"));
    cmd_with_home(home.path())
        .args(["config", "set", "settings.output", "json"])
        .assert()
        .success();
    cmd_with_home(home.path())
        .args(["config", "set", "settings.third_party_id", "42"])
        .assert()
        .success();
    // With settings.output=json persisted, plain `config show` emits JSON.
    let assert = cmd_with_home(home.path())
        .args(["config", "show"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    let parsed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(parsed["third_party_id"], 42);
    // Unset restores the default.
    cmd_with_home(home.path())
        .args(["config", "unset", "settings.third_party_id"])
        .assert()
        .success();
    let assert = cmd_with_home(home.path())
        .args(["config", "show", "-o", "json"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    let parsed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert!(parsed["third_party_id"].is_null());
}

#[cfg(unix)]
#[test]
fn config_file_has_0600_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    cmd_with_home(home.path())
        .args(["config", "set", "settings.output", "table"])
        .assert()
        .success();
    let path = home.path().join(".config/teleswap/config.toml");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "config must be 0600");
}

#[test]
fn config_set_invalid_key_exits_2() {
    let home = tempfile::tempdir().unwrap();
    cmd_with_home(home.path())
        .args(["config", "set", "not.a.key", "v"])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("unknown config key"));
}

#[test]
fn storing_key_in_config_requires_confirmation_and_aborts_on_non_tty() {
    let home = tempfile::tempdir().unwrap();
    // Piped stdin is not interactive → the confirmation aborts with exit 4.
    cmd_with_home(home.path())
        .args(["config", "set", "keys.evm_private_key", TEST_EVM_KEY])
        .write_stdin("n\n")
        .assert()
        .failure()
        .code(4)
        .stderr(predicate::str::contains("confirmation required"));
    // Nothing was written.
    assert!(!home.path().join(".config/teleswap/config.toml").exists());
    // With --yes the same command persists (and redacts its echo).
    cmd_with_home(home.path())
        .args([
            "config",
            "set",
            "keys.evm_private_key",
            TEST_EVM_KEY,
            "--yes",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("[REDACTED]"));
    let contents =
        std::fs::read_to_string(home.path().join(".config/teleswap/config.toml")).unwrap();
    assert!(contents.contains("evm_private_key"));
}

#[test]
fn config_setup_refuses_non_interactive() {
    let home = tempfile::tempdir().unwrap();
    cmd_with_home(home.path())
        .args(["config", "setup"])
        .write_stdin("\n")
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("interactive"));
}

// ---------------------------------------------------------------------------
// Fund-moving commands: validation gating without network
// ---------------------------------------------------------------------------

#[test]
fn wrap_requires_recipient_or_evm_key() {
    // BTC key present, no EVM key, no --recipient → validation error before
    // any network traffic (the API URL here is unroutable on purpose).
    cmd()
        .args([
            "wrap",
            "--amount",
            "0.001",
            "--to",
            "polygon",
            "--btc-mnemonic",
            TEST_MNEMONIC,
            "--api-url",
            "http://127.0.0.1:9",
            "--timeout",
            "2",
        ])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("--recipient is required"));
}

#[test]
fn wrap_rejects_bad_recipient_before_network() {
    cmd()
        .args([
            "wrap",
            "--amount",
            "0.001",
            "--to",
            "polygon",
            "--recipient",
            "0xnotanaddress",
            "--btc-mnemonic",
            TEST_MNEMONIC,
            "--api-url",
            "http://127.0.0.1:9",
            "--timeout",
            "2",
        ])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("invalid EVM address"));
}

#[test]
fn wrap_rejects_bad_change_address_before_network() {
    cmd()
        .args([
            "wrap",
            "--amount",
            "0.001",
            "--to",
            "polygon",
            "--recipient",
            "0x9Ba93c495BECaCb63fc2B9cDBB6e8A2208A13663",
            "--change-address",
            "notanaddress",
            "--btc-mnemonic",
            TEST_MNEMONIC,
            "--api-url",
            "http://127.0.0.1:9",
            "--timeout",
            "2",
        ])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("invalid Bitcoin address"));
    // Network-mismatched change address hard-fails too.
    cmd()
        .args([
            "wrap",
            "--amount",
            "0.001",
            "--to",
            "polygon",
            "--recipient",
            "0x9Ba93c495BECaCb63fc2B9cDBB6e8A2208A13663",
            "--change-address",
            "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx",
            "--btc-mnemonic",
            TEST_MNEMONIC,
            "--api-url",
            "http://127.0.0.1:9",
            "--timeout",
            "2",
        ])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("not valid for"));
}

#[test]
fn unwrap_rejects_bad_btc_address_before_network() {
    cmd()
        .args([
            "unwrap",
            "--amount",
            "100",
            "--from",
            "polygon",
            "--token",
            "USDT",
            "--btc-address",
            "garbage",
            "--api-url",
            "http://127.0.0.1:9",
            "--timeout",
            "2",
        ])
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("invalid Bitcoin address"));
}

// ---------------------------------------------------------------------------
// Utility commands
// ---------------------------------------------------------------------------

#[test]
fn completions_generate_for_all_shells() {
    for shell in ["bash", "zsh", "fish", "powershell"] {
        cmd().args(["completions", shell]).assert().success();
    }
    cmd()
        .args(["completions", "bash"])
        .assert()
        .stdout(predicate::str::contains("teleswap"));
}

#[test]
fn commands_catalog_is_valid_json() {
    let assert = cmd().args(["commands", "-o", "json"]).assert().success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    let parsed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert!(parsed["schema_version"].is_number());
}

#[test]
#[cfg(feature = "tui")]
fn tui_requires_a_terminal() {
    // assert_cmd runs without a TTY: the TUI must refuse cleanly instead of
    // corrupting the terminal state of whatever called it.
    cmd()
        .arg("tui")
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("interactive terminal"));
    cmd().args(["tui", "tokens"]).assert().failure().code(2);
}

#[test]
#[cfg(feature = "shell")]
fn interactive_shell_runs_piped_commands_and_exits() {
    let assert = cmd()
        .arg("interactive")
        .write_stdin("version\nnot-a-command\nmcp\nexit\n")
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr);
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "version output missing"
    );
    assert!(
        stderr.contains("TeleSwap interactive shell"),
        "banner missing"
    );
    // Unknown commands surface clap's error without ending the session...
    assert!(
        stderr.contains("not-a-command") || stdout.contains("not-a-command"),
        "unknown command should be reported"
    );
    // ...and stdio-hungry commands are rejected in-shell.
    assert!(
        stderr.contains("exclusive stdio"),
        "mcp must be rejected in-shell"
    );
}

#[test]
#[cfg(feature = "shell")]
fn interactive_shell_alias_and_eof_exit() {
    // `shell` alias works and EOF (empty stdin) ends the session cleanly.
    cmd().arg("shell").write_stdin("").assert().success();
}

#[test]
#[cfg(feature = "mcp")]
fn mcp_server_answers_initialize_list_and_offline_call() {
    let requests = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"version","arguments":{}}}"#,
        "\n",
    );
    let assert = cmd().arg("mcp").write_stdin(requests).assert().success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    let responses: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect("each MCP response line is JSON"))
        .collect();
    assert_eq!(
        responses.len(),
        3,
        "3 responses for 3 requests (not the notification)"
    );
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "teleswap");
    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"quote_wrap"));
    assert!(
        !names.contains(&"wrap"),
        "dangerous tools hidden by default"
    );
    let text = responses[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    let payload: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(payload["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(responses[2]["result"]["isError"], false);
}

#[test]
#[cfg(feature = "mcp")]
fn mcp_allow_dangerous_exposes_wrap_as_dry_run_tool() {
    let requests = concat!(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#, "\n",);
    let assert = cmd()
        .args(["mcp", "--allow-dangerous"])
        .write_stdin(requests)
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    let response: serde_json::Value = serde_json::from_str(stdout.lines().next().unwrap()).unwrap();
    let tools = response["result"]["tools"].as_array().unwrap();
    let wrap = tools
        .iter()
        .find(|t| t["name"] == "wrap")
        .expect("wrap exposed");
    assert!(
        wrap["inputSchema"]["properties"]["acknowledge_fund_moving"].is_object(),
        "acknowledgement gate must be present"
    );
}
