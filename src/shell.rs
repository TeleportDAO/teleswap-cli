//! Interactive REPL shell (`teleswap interactive`).
//!
//! Reads command lines with history (rustyline), parses each through the
//! exact same clap tree as one-shot invocations, and dispatches through the
//! shared `AppContext` path — output parity with the CLI is structural.

use clap::Parser;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;
use std::path::PathBuf;

use crate::errors::{Result, TeleswapError};
use crate::{AppContext, Command, config, dispatch};

/// Commands that cannot run inside the shell: they would fight over stdio
/// or recurse.
fn rejected_in_shell(command: &Command) -> Option<&'static str> {
    match command {
        Command::Mcp { .. } => Some("mcp needs exclusive stdio; run it as `teleswap mcp`"),
        Command::Interactive => Some("already inside the interactive shell"),
        _ => None,
    }
}

pub async fn run(ctx: &AppContext) -> Result<()> {
    // History is best-effort: an unwritable config dir must not break the
    // shell itself.
    let history_path = history_file().ok();
    let mut rl = DefaultEditor::new()
        .map_err(|e| TeleswapError::Config(format!("failed to initialize the shell: {e}")))?;
    if let Some(ref path) = history_path {
        let _ = rl.load_history(path);
    }

    let banner = if crate::brand::stdout_colors_enabled() {
        // TeleSwap green, matching the site accent.
        "\x1b[1;38;2;34;197;94m◆ TeleSwap\x1b[0m interactive shell — type any command, 'help', or 'exit'"
            .to_string()
    } else {
        "TeleSwap interactive shell — type any command, 'help', or 'exit'".to_string()
    };
    eprintln!("{banner}");
    eprintln!("Example: quote wrap --amount 0.001 --to polygon");
    eprintln!();

    let prompt = if crate::brand::stdout_colors_enabled() {
        "\x1b[1;38;2;34;197;94mteleswap>\x1b[0m ".to_string()
    } else {
        "teleswap> ".to_string()
    };

    loop {
        match rl.readline(&prompt) {
            Ok(line) => {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                // Never persist a line that embeds key material to the on-disk
                // history file (or in-session recall). The command still runs.
                if !line_has_secret(line) {
                    let _ = rl.add_history_entry(line);
                }
                match line {
                    "exit" | "quit" => break,
                    "help" | "?" => {
                        print_shell_help();
                        continue;
                    }
                    _ => {}
                }
                run_line(ctx, line).await;
            }
            Err(ReadlineError::Interrupted | ReadlineError::Eof) => break,
            Err(e) => {
                eprintln!("shell error: {e}");
                break;
            }
        }
    }

    if let Some(ref path) = history_path
        && rl.save_history(path).is_ok()
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
    }
    Ok(())
}

/// Parse and dispatch one shell line. Errors render but never end the
/// session.
async fn run_line(ctx: &AppContext, line: &str) {
    let words = shell_words(line);
    let argv: Vec<String> = std::iter::once("teleswap".to_string())
        .chain(words)
        .collect();
    let cli = match crate::Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(e) => {
            // clap renders its own help/usage text.
            let _ = e.print();
            return;
        }
    };
    let Some(command) = cli.command else {
        print_shell_help();
        return;
    };
    if let Some(reason) = rejected_in_shell(&command) {
        eprintln!("not available in the shell: {reason}");
        return;
    }
    if cli.btc_key_stdin || cli.evm_key_stdin {
        eprintln!(
            "--btc-key-stdin/--evm-key-stdin cannot be used inside the shell \
             (stdin belongs to the prompt); use env vars or --*-key-file"
        );
        return;
    }

    // Per-line overrides layered over the session context.
    let format = cli.output.unwrap_or(ctx.format);
    let line_ctx = AppContext {
        format,
        verbose: cli.verbose || ctx.verbose,
        testnet: cli.testnet || ctx.testnet,
        api_url: match cli.api_url {
            Some(ref url) => match crate::validate_base_url(url) {
                Ok(u) => u,
                Err(e) => {
                    crate::output::render_error(format, &e);
                    return;
                }
            },
            None => ctx.api_url.clone(),
        },
        btc_api_url: ctx.btc_api_url.clone(),
        btc_fallback_url: ctx.btc_fallback_url.clone(),
        rpc_url: cli.rpc_url.clone().or_else(|| ctx.rpc_url.clone()),
        third_party_id: cli.third_party_id.or(ctx.third_party_id),
        yes: cli.yes || ctx.yes,
        timeout_secs: cli.timeout.unwrap_or(ctx.timeout_secs),
        key_flags: crate::wallet::KeyFlags {
            btc_key: cli.btc_key.map(config::SecretValue::new),
            btc_mnemonic: cli.btc_mnemonic.map(config::SecretValue::new),
            btc_derivation_path: cli.btc_derivation_path,
            btc_address_type: cli.btc_address_type,
            evm_key: cli.evm_key.map(config::SecretValue::new),
            evm_mnemonic: cli.evm_mnemonic.map(config::SecretValue::new),
            evm_derivation_path: cli.evm_derivation_path,
        },
        config: config::load().unwrap_or_default(),
        mcp_mode: false,
    };
    // Session-level key flags still apply when the line sets none.
    let line_ctx = merge_session_keys(line_ctx, ctx);
    if let Err(e) = Box::pin(dispatch(&line_ctx, command)).await {
        crate::output::render_error(line_ctx.format, &e);
    }
}

fn merge_session_keys(mut line_ctx: AppContext, session: &AppContext) -> AppContext {
    let lk = &mut line_ctx.key_flags;
    let sk = &session.key_flags;
    if lk.btc_key.is_none() && lk.btc_mnemonic.is_none() {
        lk.btc_key = sk.btc_key.clone();
        lk.btc_mnemonic = sk.btc_mnemonic.clone();
        if lk.btc_derivation_path.is_none() {
            lk.btc_derivation_path = sk.btc_derivation_path.clone();
        }
        if lk.btc_address_type.is_none() {
            lk.btc_address_type = sk.btc_address_type;
        }
    }
    if lk.evm_key.is_none() && lk.evm_mnemonic.is_none() {
        lk.evm_key = sk.evm_key.clone();
        lk.evm_mnemonic = sk.evm_mnemonic.clone();
        if lk.evm_derivation_path.is_none() {
            lk.evm_derivation_path = sk.evm_derivation_path.clone();
        }
    }
    line_ctx
}

fn history_file() -> Result<PathBuf> {
    let dir = config::config_dir()?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("history"))
}

fn print_shell_help() {
    println!("Every teleswap command works here without the 'teleswap' prefix:");
    println!("  networks, tokens, price, quote wrap/unwrap, fees,");
    println!("  status, history, waiting, utxos, rpc, contracts,");
    println!("  wrap, unwrap, wallet btc/evm, config, tui, version");
    println!();
    println!("Shell extras:  help  ·  exit/quit  ·  Ctrl-D to leave");
    println!("Use --help on any command for its flags.");
}

/// True when a command line embeds key material that must not be written to
/// the persistent history file. The stdin/file key sources carry no secret in
/// the line itself and are deliberately not matched.
fn line_has_secret(line: &str) -> bool {
    // Flags whose value on the line IS the secret. Matched as whole tokens so
    // the `--*-key-file` / `--*-key-stdin` variants (no inline secret) don't
    // trip the check.
    const SECRET_FLAGS: &[&str] = &["--btc-key", "--evm-key", "--btc-mnemonic", "--evm-mnemonic"];
    let mut tokens = line.split(|c: char| c.is_whitespace() || c == '=');
    if tokens.any(|tok| SECRET_FLAGS.contains(&tok)) {
        return true;
    }
    // `config set keys.<...> <value>` persists a secret via its arguments.
    let words: Vec<&str> = line.split_whitespace().collect();
    words.first() == Some(&"config")
        && words.get(1) == Some(&"set")
        && words.get(2).is_some_and(|k| k.starts_with("keys."))
}

/// Split a shell line into words with simple quoting rules.
fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    for ch in line.chars() {
        if escape {
            current.push(ch);
            escape = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escape = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_words_basic_and_quoted() {
        assert_eq!(shell_words("price BTC ETH"), vec!["price", "BTC", "ETH"]);
        assert_eq!(
            shell_words("history \"bc1q abc\" --limit 3"),
            vec!["history", "bc1q abc", "--limit", "3"]
        );
        assert_eq!(shell_words("status 'a b'"), vec!["status", "a b"]);
        assert_eq!(shell_words("a\\ b"), vec!["a b"]);
        assert_eq!(shell_words("   "), Vec::<String>::new());
    }

    #[test]
    fn secret_bearing_lines_are_kept_out_of_history() {
        // Inline key/mnemonic flags, in both `--flag value` and `--flag=value`
        // forms, and `config set keys.*` must be treated as secret.
        assert!(line_has_secret(
            "wrap --amount 0.001 --to polygon --btc-key L1aW4aub..."
        ));
        assert!(line_has_secret("unwrap --evm-key=0xabc123 --from ethereum"));
        assert!(line_has_secret("wrap --btc-mnemonic \"a b c d\""));
        assert!(line_has_secret("config set keys.btcPrivateKey L1aW..."));

        // Non-secret sources and ordinary commands must be recallable.
        assert!(!line_has_secret(
            "wrap --amount 0.001 --btc-key-file /run/k"
        ));
        assert!(!line_has_secret("wrap --btc-key-stdin --to polygon"));
        assert!(!line_has_secret("config set settings.testnet true"));
        assert!(!line_has_secret("price BTC ETH"));
        assert!(!line_has_secret("quote wrap --amount 0.01 --to polygon"));
    }

    #[test]
    fn mcp_and_nested_shell_are_rejected() {
        assert!(
            rejected_in_shell(&Command::Mcp {
                allow_dangerous: false
            })
            .is_some()
        );
        assert!(rejected_in_shell(&Command::Interactive).is_some());
        assert!(rejected_in_shell(&Command::Networks).is_none());
        assert!(rejected_in_shell(&Command::Rpc).is_none());
    }
}
