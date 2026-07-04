//! Utility commands: completions, commands catalog, version.

use clap::CommandFactory;
use serde_json::json;

use crate::errors::Result;
use crate::output::CommandOutput;

/// `teleswap completions <shell>` — writes the script to stdout directly.
pub fn completions(shell: clap_complete::Shell) {
    let mut cmd = crate::Cli::command();
    clap_complete::generate(shell, &mut cmd, "teleswap", &mut std::io::stdout());
}

/// `teleswap commands` — the machine-readable tool catalog (JSON, verbatim).
pub fn commands_catalog() -> Result<CommandOutput> {
    let catalog: serde_json::Value = serde_json::from_str(crate::assets::TOOL_CATALOG_JSON)
        .map_err(|e| crate::errors::TeleswapError::Parse(format!("embedded catalog: {e}")))?;
    // Table mode gets a compact command list; JSON mode the full catalog.
    let mut rows = Vec::new();
    if let Some(groups) = catalog["groups"].as_array() {
        for group in groups {
            if let Some(cmds) = group["commands"].as_array() {
                for c in cmds {
                    rows.push(vec![
                        c["name"].as_str().unwrap_or("?").to_string(),
                        c["description"].as_str().unwrap_or("").to_string(),
                        if c["dangerous"].as_bool().unwrap_or(false) {
                            "yes".into()
                        } else {
                            "no".into()
                        },
                    ]);
                }
            }
        }
    }
    Ok(CommandOutput::new(
        catalog,
        vec!["Command", "Description", "Moves funds"],
        rows,
    ))
}

/// `teleswap version`
pub fn version() -> Result<CommandOutput> {
    let version = env!("CARGO_PKG_VERSION");
    let commit = env!("TELESWAP_BUILD_COMMIT");
    let date = env!("TELESWAP_BUILD_DATE");
    let target = env!("TELESWAP_BUILD_TARGET");
    let pairs = vec![
        ("Version", version.to_string()),
        ("Commit", commit.to_string()),
        ("Built", date.to_string()),
        ("Target", target.to_string()),
    ];
    Ok(CommandOutput::key_value(
        json!({
            "version": version,
            "commit": commit,
            "build_date": date,
            "target": target,
        }),
        pairs,
    ))
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    /// The embedded tool catalog must stay in lockstep with the clap tree:
    /// every user-visible command path needs a catalog entry, and every
    /// catalog entry must exist as a real command.
    #[test]
    fn tool_catalog_covers_every_clap_command() {
        let catalog: serde_json::Value =
            serde_json::from_str(crate::assets::TOOL_CATALOG_JSON).unwrap();
        let mut catalog_names: Vec<String> = Vec::new();
        for group in catalog["groups"].as_array().unwrap() {
            for c in group["commands"].as_array().unwrap() {
                catalog_names.push(c["name"].as_str().unwrap().to_string());
            }
        }

        // Walk the clap tree to leaf command paths.
        fn walk(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) {
            let has_subs = cmd.get_subcommands().next().is_some();
            if !has_subs {
                out.push(prefix.trim().to_string());
                return;
            }
            for sub in cmd.get_subcommands() {
                if sub.get_name() == "help" {
                    continue;
                }
                walk(sub, &format!("{prefix} {}", sub.get_name()), out);
            }
        }
        let mut clap_paths = Vec::new();
        for sub in crate::Cli::command().get_subcommands() {
            if sub.get_name() == "help" {
                continue;
            }
            walk(sub, sub.get_name(), &mut clap_paths);
        }

        for path in &clap_paths {
            assert!(
                catalog_names.contains(path),
                "clap command {path:?} is missing from agents/tool-catalog.json"
            );
        }
        // The catalog documents the full command surface; entries whose
        // cargo feature is compiled out are exempt from the reverse check.
        let feature_gated = [
            ("tui", cfg!(feature = "tui")),
            ("interactive", cfg!(feature = "shell")),
            ("mcp", cfg!(feature = "mcp")),
        ];
        for name in &catalog_names {
            if feature_gated
                .iter()
                .any(|(gated, enabled)| gated == name && !enabled)
            {
                continue;
            }
            assert!(
                clap_paths.contains(name),
                "catalog entry {name:?} has no matching clap command"
            );
        }
    }

    /// Fund-moving commands must be flagged dangerous in the catalog.
    #[test]
    fn dangerous_flags_match_reality() {
        let catalog: serde_json::Value =
            serde_json::from_str(crate::assets::TOOL_CATALOG_JSON).unwrap();
        let mut dangerous: Vec<String> = Vec::new();
        for group in catalog["groups"].as_array().unwrap() {
            for c in group["commands"].as_array().unwrap() {
                if c["dangerous"].as_bool() == Some(true) {
                    dangerous.push(c["name"].as_str().unwrap().to_string());
                }
            }
        }
        dangerous.sort();
        assert_eq!(dangerous, vec!["unwrap", "wrap"]);
    }
}
