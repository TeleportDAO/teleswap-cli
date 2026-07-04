//! ratatui styles derived from the shared TeleSwap brand palette.

use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, BorderType};

use crate::brand;

pub fn green() -> Color {
    Color::Rgb(brand::GREEN.0, brand::GREEN.1, brand::GREEN.2)
}

pub fn orange() -> Color {
    Color::Rgb(brand::ORANGE.0, brand::ORANGE.1, brand::ORANGE.2)
}

pub fn red() -> Color {
    Color::Rgb(brand::RED.0, brand::RED.1, brand::RED.2)
}

pub fn dim() -> Color {
    Color::Rgb(brand::DIM.0, brand::DIM.1, brand::DIM.2)
}

pub fn fg() -> Color {
    Color::Rgb(brand::FG.0, brand::FG.1, brand::FG.2)
}

pub fn bg() -> Color {
    Color::Rgb(brand::BG.0, brand::BG.1, brand::BG.2)
}

pub fn title_style() -> Style {
    Style::new().fg(green()).add_modifier(Modifier::BOLD)
}

pub fn header_style() -> Style {
    Style::new().fg(green()).add_modifier(Modifier::BOLD)
}

pub fn value_style() -> Style {
    Style::new().fg(fg())
}

pub fn btc_style() -> Style {
    Style::new().fg(orange()).add_modifier(Modifier::BOLD)
}

pub fn dim_style() -> Style {
    Style::new().fg(dim())
}

pub fn error_style() -> Style {
    Style::new().fg(red()).add_modifier(Modifier::BOLD)
}

pub fn ok_style() -> Style {
    Style::new().fg(green())
}

/// Selection: black-on-green, mirroring the site's high-contrast accent.
pub fn selected_style() -> Style {
    Style::new()
        .fg(bg())
        .bg(green())
        .add_modifier(Modifier::BOLD)
}

pub fn focus_style() -> Style {
    Style::new().fg(green()).add_modifier(Modifier::BOLD)
}

/// A rounded, green-bordered block with a bold title — the TUI frame look.
pub fn panel(title: &str) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(green()))
        .title(ratatui::text::Span::styled(
            format!(" {title} "),
            title_style(),
        ))
}

/// A dim panel for secondary content.
pub fn panel_dim(title: &str) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(dim()))
        .title(ratatui::text::Span::styled(
            format!(" {title} "),
            Style::new().fg(fg()).add_modifier(Modifier::BOLD),
        ))
}
