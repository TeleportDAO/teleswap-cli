//! Branded welcome splash shown when `teleswap` runs with no arguments —
//! an ANSI-Shadow logo plus a quick-start box, modelled on the CoinGecko
//! CLI welcome screen but in TeleSwap brand colors.
//!
//! Everything is written to **stderr** so stdout stays clean for pipes and
//! agents; `--help` still produces the full clap help on stdout.

use std::io::IsTerminal;

/// Inner width of the welcome box (between the `|` borders).
const BOX_INNER: usize = 80;

/// "TELESWAP" in the ANSI Shadow figlet font (the same font as the
/// CoinGecko CLI banner), assembled per letter and width-checked by a test.
pub const LOGO: [&str; 6] = [
    "████████╗███████╗██╗     ███████╗███████╗██╗    ██╗ █████╗ ██████╗ ",
    "╚══██╔══╝██╔════╝██║     ██╔════╝██╔════╝██║    ██║██╔══██╗██╔══██╗",
    "   ██║   █████╗  ██║     █████╗  ███████╗██║ █╗ ██║███████║██████╔╝",
    "   ██║   ██╔══╝  ██║     ██╔══╝  ╚════██║██║███╗██║██╔══██║██╔═══╝ ",
    "   ██║   ███████╗███████╗███████╗███████║╚███╔███╔╝██║  ██║██║     ",
    "   ╚═╝   ╚══════╝╚══════╝╚══════╝╚══════╝ ╚══╝╚══╝ ╚═╝  ╚═╝╚═╝     ",
];

const GREEN: &str = "\x1b[1;38;2;34;197;94m"; // #22c55e bold
const ORANGE: &str = "\x1b[1;38;2;247;147;26m"; // #f7931a bold
const BLUE: &str = "\x1b[38;2;96;165;250m"; // #60a5fa
const DIM: &str = "\x1b[2m";
const RESET: &str = "\x1b[0m";

fn stderr_colors_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal()
}

/// Print the splash to stderr.
pub fn print() {
    eprint!("{}", render(stderr_colors_enabled()));
}

/// One styled segment of a box row: (text, optional ANSI style).
type Seg<'a> = (&'a str, Option<&'a str>);

/// Render the full splash. Pure so tests can assert the layout.
pub fn render(colored: bool) -> String {
    let mut out = String::new();

    // Logo.
    out.push('\n');
    for line in LOGO {
        if colored {
            out.push_str(GREEN);
            out.push_str(line);
            out.push_str(RESET);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out.push('\n');

    let top = format!("+{}+\n", "-".repeat(BOX_INNER));
    let blank = format!("|{}|\n", " ".repeat(BOX_INNER));
    let sep = row(&[(&"-".repeat(BOX_INNER - 2), Some(DIM))], colored);

    out.push_str(&top);
    out.push_str(&blank);
    let version = format!("v{}", env!("CARGO_PKG_VERSION"));
    out.push_str(&row(
        &[("◆ TeleSwap CLI ", Some(GREEN)), (&version, None)],
        colored,
    ));
    out.push_str(&row(
        &[("Official Bitcoin → EVM Bridge CLI", Some(ORANGE))],
        colored,
    ));
    out.push_str(&blank);
    out.push_str(&sep);
    out.push_str(&blank);
    out.push_str(&row(&[("  Quick Start", None)], colored));
    out.push_str(&blank);
    for (cmd, comment) in quick_start() {
        out.push_str(&cmd_row(cmd, comment, colored));
    }
    out.push_str(&blank);
    out.push_str(&sep);
    out.push_str(&blank);
    out.push_str(&row(
        &[
            ("  ", None),
            ("Docs: ", Some(DIM)),
            ("https://docs.teleswap.xyz", Some(BLUE)),
        ],
        colored,
    ));
    out.push_str(&row(
        &[
            ("  ", None),
            ("Repo: ", Some(DIM)),
            ("https://github.com/TeleportDAO/teleswap-cli", Some(BLUE)),
        ],
        colored,
    ));
    out.push_str(&blank);
    out.push_str(&top);
    out.push('\n');
    out
}

/// Quick-start rows: (command, comment). Kept honest — every row shown
/// exists in this build (feature-gated commands appear only when compiled
/// in) and the dangerous ones are shown in their dry-run form.
fn quick_start() -> Vec<(&'static str, &'static str)> {
    let mut rows = vec![
        ("teleswap networks", "# Supported networks"),
        ("teleswap price BTC", "# Live BTC price"),
        (
            "teleswap quote wrap --amount 0.001 --to polygon",
            "# Quote BTC → token",
        ),
        ("teleswap status <txid>", "# Track a wrap/unwrap"),
        ("teleswap wrap --psbt-only ...", "# Build a wrap (dry-run)"),
        (
            "teleswap unwrap --inputs-only ...",
            "# Unwrap call (keyless)",
        ),
    ];
    if cfg!(feature = "tui") {
        rows.push(("teleswap tui", "# Interactive dashboard"));
    }
    if cfg!(feature = "shell") {
        rows.push(("teleswap interactive", "# REPL shell"));
    }
    rows
}

/// Visible width in terminal cells (all glyphs used here are single-cell).
fn visible_width(s: &str) -> usize {
    s.chars().count()
}

/// A box row from styled segments, padded to the box width.
fn row(segments: &[Seg], colored: bool) -> String {
    let visible: usize = 1 + segments
        .iter()
        .map(|(t, _)| visible_width(t))
        .sum::<usize>();
    let pad = BOX_INNER.saturating_sub(visible + 1);
    let mut line = String::from("| ");
    for (text, style) in segments {
        match style {
            Some(style) if colored => {
                line.push_str(style);
                line.push_str(text);
                line.push_str(RESET);
            }
            _ => line.push_str(text),
        }
    }
    line.push_str(&" ".repeat(pad));
    line.push_str(" |\n");
    line
}

/// A quick-start command row: `$` in green, the command plain, the comment
/// dimmed, columns aligned.
fn cmd_row(cmd: &str, comment: &str, colored: bool) -> String {
    const CMD_COL: usize = 48;
    let cmd_pad = CMD_COL.saturating_sub(visible_width(cmd));
    let padded_cmd = format!("{cmd}{}", " ".repeat(cmd_pad));
    let segs: [Seg; 4] = [
        ("  ", None),
        ("$ ", Some(GREEN)),
        (&padded_cmd, None),
        (comment, Some(DIM)),
    ];
    row(&segs, colored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_rows_have_equal_width() {
        let widths: Vec<usize> = LOGO.iter().map(|l| l.chars().count()).collect();
        assert!(
            widths.iter().all(|w| *w == widths[0]),
            "ragged logo rows: {widths:?}"
        );
        assert!(widths[0] <= BOX_INNER, "logo wider than the box");
    }

    #[test]
    fn plain_splash_box_is_aligned() {
        let splash = render(false);
        let box_lines: Vec<&str> = splash
            .lines()
            .filter(|l| l.starts_with('|') || l.starts_with('+'))
            .collect();
        assert!(box_lines.len() > 10, "box missing");
        for line in &box_lines {
            assert_eq!(
                line.chars().count(),
                BOX_INNER + 2,
                "misaligned box line: {line:?}"
            );
        }
        assert!(splash.contains("◆ TeleSwap CLI"));
        assert!(splash.contains(concat!("v", env!("CARGO_PKG_VERSION"))));
        assert!(splash.contains("Official Bitcoin → EVM Bridge CLI"));
        assert!(splash.contains("Quick Start"));
        assert!(splash.contains("docs.teleswap.xyz"));
        assert!(!splash.contains('\x1b'), "plain render must carry no ANSI");
    }

    #[test]
    fn colored_splash_uses_brand_truecolor() {
        let splash = render(true);
        assert!(splash.contains("38;2;34;197;94"), "brand green missing");
        assert!(splash.contains("38;2;247;147;26"), "bitcoin orange missing");
    }

    #[test]
    fn ansi_literals_stay_in_lockstep_with_the_brand_palette() {
        use crate::brand;
        let (r, g, b) = brand::GREEN;
        assert_eq!(GREEN, format!("\x1b[1;38;2;{r};{g};{b}m"));
        let (r, g, b) = brand::ORANGE;
        assert_eq!(ORANGE, format!("\x1b[1;38;2;{r};{g};{b}m"));
    }

    #[test]
    fn quick_start_commands_exist_in_the_clap_tree() {
        use clap::CommandFactory;
        let cmd = crate::Cli::command();
        let names: Vec<String> = cmd
            .get_subcommands()
            .map(|c| c.get_name().to_string())
            .collect();
        for (quick, _) in quick_start() {
            let sub = quick
                .split_whitespace()
                .nth(1)
                .expect("quick-start entries start with 'teleswap <cmd>'");
            assert!(
                names.contains(&sub.to_string()),
                "quick-start references unknown command {sub:?}"
            );
        }
    }
}
