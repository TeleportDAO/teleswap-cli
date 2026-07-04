//! TeleSwap brand palette, sampled from teleswap.xyz.
//!
//! The site is a near-black terminal-mono aesthetic with a green primary
//! accent (`#22c55e` — glows, packet animations, section labels) and
//! Bitcoin orange (`#f7931a`) as the asset accent. One palette feeds the
//! TUI theme, clap help styling, and table headers so every surface
//! matches.

use std::io::IsTerminal;

/// Primary brand accent — TeleSwap green `#22c55e`.
pub const GREEN: (u8, u8, u8) = (34, 197, 94);
/// Asset accent — Bitcoin orange `#f7931a`.
pub const ORANGE: (u8, u8, u8) = (247, 147, 26);
/// Danger — red-500 `#ef4444` (same Tailwind family the site uses).
pub const RED: (u8, u8, u8) = (239, 68, 68);
/// Dim/help text — neutral-500 `#737373`.
pub const DIM: (u8, u8, u8) = (115, 115, 115);
/// Foreground text — neutral-200 `#e5e5e5`.
pub const FG: (u8, u8, u8) = (229, 229, 229);
/// Background — near-black `#0a0a0a` (TUI never repaints terminals that
/// already run dark; used only for selection contrast).
pub const BG: (u8, u8, u8) = (10, 10, 10);

/// Whether branded colors may be written to stdout: an interactive
/// terminal without `NO_COLOR`. Table snapshots in tests and piped/agent
/// output stay plain.
pub fn stdout_colors_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal()
}

/// Branded styles for clap's help output (headers/usage in TeleSwap green,
/// command and flag literals in Bitcoin orange). clap's anstream layer
/// already strips these for non-TTY output and honours NO_COLOR.
pub const CLAP_STYLES: clap::builder::styling::Styles = {
    use clap::builder::styling::{Color, RgbColor, Style, Styles};
    const GREEN_C: Option<Color> = Some(Color::Rgb(RgbColor(GREEN.0, GREEN.1, GREEN.2)));
    const ORANGE_C: Option<Color> = Some(Color::Rgb(RgbColor(ORANGE.0, ORANGE.1, ORANGE.2)));
    const DIM_C: Option<Color> = Some(Color::Rgb(RgbColor(DIM.0, DIM.1, DIM.2)));
    Styles::styled()
        .header(Style::new().bold().fg_color(GREEN_C))
        .usage(Style::new().bold().fg_color(GREEN_C))
        .literal(Style::new().bold().fg_color(ORANGE_C))
        .placeholder(Style::new().fg_color(DIM_C))
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_matches_site_hex_codes() {
        assert_eq!(GREEN, (0x22, 0xc5, 0x5e));
        assert_eq!(ORANGE, (0xf7, 0x93, 0x1a));
        assert_eq!(DIM, (0x73, 0x73, 0x73));
        assert_eq!(BG, (0x0a, 0x0a, 0x0a));
    }
}
