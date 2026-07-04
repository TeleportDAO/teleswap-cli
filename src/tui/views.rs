//! Rendering for every TUI tab. Pure functions of `&App` — testable with
//! ratatui's TestBackend.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Cell, Clear, Paragraph, Row, Table, TableState, Tabs, Wrap};
use serde_json::Value;

use super::app::{App, Direction, QuoteField, Slot, Tab};
use super::theme;

pub fn render(app: &App, frame: &mut Frame) {
    let [header, tabs_bar, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    render_header(app, frame, header);
    render_tabs(app, frame, tabs_bar);
    match app.tab {
        Tab::Overview => render_overview(app, frame, body),
        Tab::Tokens => render_tokens(app, frame, body),
        Tab::Quote => render_quote(app, frame, body),
    }
    render_status(app, frame, status);

    if app.help_open {
        render_help(frame);
    }
}

fn render_header(app: &App, frame: &mut Frame, area: Rect) {
    let env = if app.testnet { "TESTNET" } else { "mainnet" };
    let line = Line::from(vec![
        Span::styled(" ◆ TeleSwap", theme::title_style()),
        Span::styled(" — trustless BTC bridge dashboard", theme::dim_style()),
    ]);
    frame.render_widget(Paragraph::new(line), area);
    let right = Line::from(Span::styled(format!("{env} "), theme::btc_style()));
    frame.render_widget(Paragraph::new(right).alignment(Alignment::Right), area);
}

fn render_tabs(app: &App, frame: &mut Frame, area: Rect) {
    let titles: Vec<Line> = Tab::ALL.iter().map(|t| Line::from(t.title())).collect();
    let selected = Tab::ALL.iter().position(|t| *t == app.tab).unwrap_or(0);
    let tabs = Tabs::new(titles)
        .select(selected)
        .style(theme::dim_style())
        .highlight_style(theme::selected_style())
        .divider(Span::styled("·", theme::dim_style()));
    frame.render_widget(tabs, area);
}

fn render_status(app: &App, frame: &mut Frame, area: Rect) {
    let hints = match app.tab {
        Tab::Overview => "r refresh · 1-3/Tab switch · ? help · q quit",
        Tab::Tokens => "j/k navigate · n cycle network filter · r refresh · q quit",
        Tab::Quote => "↑/↓ field · ←/→ change · type amount · Enter quote · q quit",
    };
    let loading = matches!(app.networks, Slot::Loading)
        || matches!(app.fees, Slot::Loading)
        || app.quote.fetching;
    let state = if loading {
        "⟳ fetching…"
    } else {
        "● live"
    };
    let line = Line::from(vec![
        Span::styled(format!(" {state}  "), theme::ok_style()),
        Span::styled(hints, theme::dim_style()),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

// ---- Overview --------------------------------------------------------------

fn render_overview(app: &App, frame: &mut Frame, area: Rect) {
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(42), Constraint::Percentage(58)]).areas(area);
    let [price_area, fees_area] =
        Layout::vertical([Constraint::Length(6), Constraint::Min(4)]).areas(left);
    let networks_area = right;

    // Bitcoin price panel.
    let price_text = match (&app.networks, app.btc_price()) {
        (Slot::Loading, _) => Text::from(Span::styled("fetching…", theme::dim_style())),
        (Slot::Failed(e), _) => {
            Text::from(Span::styled(format!("error: {e}"), theme::error_style()))
        }
        (_, Some(price)) => Text::from(vec![
            Line::default(),
            Line::from(Span::styled(format!("  $ {price}"), theme::btc_style())),
            Line::from(Span::styled("  per BTC", theme::dim_style())),
        ]),
        (_, None) => Text::from(Span::styled("price unavailable", theme::dim_style())),
    };
    frame.render_widget(
        Paragraph::new(price_text).block(theme::panel("Bitcoin")),
        price_area,
    );

    // Fee snapshot (polygon).
    let fee_lines = fee_lines(&app.fees);
    frame.render_widget(
        Paragraph::new(fee_lines)
            .wrap(Wrap { trim: true })
            .block(theme::panel_dim("Fees — polygon")),
        fees_area,
    );

    // Networks table.
    let rows: Vec<Row> = match &app.networks {
        Slot::Ready(nt) => {
            let mut nets = nt.target_networks.clone();
            nets.sort_by(|a, b| a.name.cmp(&b.name));
            std::iter::once(Row::new(vec![
                Cell::from("bitcoin"),
                Cell::from("source"),
                Cell::from(Span::styled("Active", theme::ok_style())),
            ]))
            .chain(nets.iter().map(|n| {
                let status = n.status.clone().unwrap_or_default();
                let status_cell = if status == "Active" {
                    Cell::from(Span::styled(status, theme::ok_style()))
                } else {
                    Cell::from(Span::styled(status, theme::error_style()))
                };
                Row::new(vec![
                    Cell::from(n.name.clone()),
                    Cell::from(crate::assets::network_kind(&n.name).to_string()),
                    status_cell,
                ])
            }))
            .collect()
        }
        Slot::Loading => vec![Row::new(vec![Cell::from("fetching…")])],
        Slot::Failed(e) => vec![Row::new(vec![Cell::from(Span::styled(
            e.clone(),
            theme::error_style(),
        ))])],
    };
    let networks_table = Table::new(
        rows,
        [
            Constraint::Length(12),
            Constraint::Length(12),
            Constraint::Min(8),
        ],
    )
    .header(header_row(&["Network", "Type", "Status"]))
    .block(theme::panel("Networks"));
    frame.render_widget(networks_table, networks_area);
}

fn fee_lines(fees: &Slot<Value>) -> Vec<Line<'static>> {
    match fees {
        Slot::Loading => vec![Line::from(Span::styled("fetching…", theme::dim_style()))],
        Slot::Failed(e) => vec![Line::from(Span::styled(
            format!("error: {e}"),
            theme::error_style(),
        ))],
        Slot::Ready(v) => {
            let mut lines = Vec::new();
            let mut push = |label: &str, value: Option<String>| {
                if let Some(value) = value {
                    lines.push(Line::from(vec![
                        Span::styled(format!("{label:<22}"), theme::dim_style()),
                        Span::styled(value, theme::value_style()),
                    ]));
                }
            };
            push(
                "Locker fee",
                v.get("lockerPercentageFee").map(|p| format!("{p}%")),
            );
            push(
                "Unwrap network fee",
                v.get("unwrapNetworkFeeSatoshi")
                    .and_then(Value::as_u64)
                    .map(|s| format!("{s} sats")),
            );
            push(
                "Unwrap minimum",
                v.get("unwrapMinimumReceiveAmount")
                    .and_then(Value::as_str)
                    .map(|s| format!("{s} BTC")),
            );
            push(
                "Wrap gas used",
                v.get("gasUsedWrap")
                    .and_then(Value::as_u64)
                    .map(|g| g.to_string()),
            );
            if lines.is_empty() {
                lines.push(Line::from(Span::styled("no fee data", theme::dim_style())));
            }
            lines
        }
    }
}

// ---- Tokens -------------------------------------------------------------------

fn render_tokens(app: &App, frame: &mut Frame, area: Rect) {
    let rows_data = app.token_rows();
    let rows: Vec<Row> = if rows_data.is_empty() {
        match &app.networks {
            Slot::Loading => vec![Row::new(vec![Cell::from("fetching…")])],
            Slot::Failed(e) => vec![Row::new(vec![Cell::from(Span::styled(
                e.clone(),
                theme::error_style(),
            ))])],
            _ => vec![Row::new(vec![Cell::from("no tokens")])],
        }
    } else {
        rows_data
            .iter()
            .map(|r| {
                Row::new(vec![
                    Cell::from(r[0].clone()),
                    Cell::from(Span::styled(r[1].clone(), theme::btc_style())),
                    Cell::from(r[2].clone()),
                    Cell::from(r[3].clone()),
                    Cell::from(Span::styled(r[4].clone(), theme::ok_style())),
                ])
            })
            .collect()
    };
    let mut state = TableState::default();
    if !rows_data.is_empty() {
        state.select(Some(app.token_cursor.min(rows_data.len() - 1)));
    }
    let filter_label = app
        .token_filter
        .clone()
        .unwrap_or_else(|| "all networks".into());
    let title = format!("Tokens — {filter_label}");
    let table = Table::new(
        rows,
        [
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Min(18),
            Constraint::Length(9),
            Constraint::Length(14),
        ],
    )
    .header(header_row(&[
        "Network", "Symbol", "Name", "Decimals", "Price",
    ]))
    .row_highlight_style(theme::selected_style())
    .highlight_symbol("▶ ")
    .block(theme::panel(&title));
    frame.render_stateful_widget(table, area, &mut state);
}

// ---- Quote --------------------------------------------------------------------

fn render_quote(app: &App, frame: &mut Frame, area: Rect) {
    let [form_area, result_area] =
        Layout::horizontal([Constraint::Length(44), Constraint::Min(30)]).areas(area);

    let networks = app.quote_networks();
    let network = networks
        .get(app.quote.network_idx)
        .cloned()
        .unwrap_or_else(|| "…".into());
    let tokens = app.quote_tokens(&network);
    let token = tokens
        .get(app.quote.token_idx)
        .cloned()
        .unwrap_or_else(|| "(native)".into());

    let direction_label = match app.quote.direction {
        Direction::Wrap => "Wrap   BTC → token",
        Direction::Unwrap => "Unwrap token → BTC",
    };
    let amount_unit = match app.quote.direction {
        Direction::Wrap => "BTC",
        Direction::Unwrap => {
            if token == "(native)" {
                "native units"
            } else {
                token.as_str()
            }
        }
    };

    let field = |label: &str, value: String, focused: bool, editable: bool| -> Line<'static> {
        let marker = if focused { "▶ " } else { "  " };
        let value_span = if focused && editable {
            Span::styled(format!("{value}▏"), theme::focus_style())
        } else if focused {
            Span::styled(format!("‹ {value} ›"), theme::focus_style())
        } else {
            Span::styled(value, theme::value_style())
        };
        Line::from(vec![
            Span::styled(marker.to_string(), theme::focus_style()),
            Span::styled(format!("{label:<10}"), theme::dim_style()),
            value_span,
        ])
    };

    let lines = vec![
        Line::default(),
        field(
            "Direction",
            direction_label.to_string(),
            app.quote.focus == QuoteField::Direction,
            false,
        ),
        Line::default(),
        field(
            "Network",
            network.clone(),
            app.quote.focus == QuoteField::Network,
            false,
        ),
        Line::default(),
        field(
            "Token",
            token.clone(),
            app.quote.focus == QuoteField::Token,
            false,
        ),
        Line::default(),
        field(
            "Amount",
            format!("{} {amount_unit}", app.quote.amount),
            app.quote.focus == QuoteField::Amount,
            true,
        ),
        Line::default(),
        Line::from(Span::styled(
            "  Enter to fetch the live quote",
            theme::dim_style(),
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines).block(theme::panel("Get a quote")),
        form_area,
    );

    // Result panel.
    let result_lines: Vec<Line> = if app.quote.fetching {
        vec![
            Line::default(),
            Line::from(Span::styled("  ⟳ fetching quote…", theme::dim_style())),
        ]
    } else {
        match &app.quote.result {
            None => vec![
                Line::default(),
                Line::from(Span::styled(
                    "  Fill the form and press Enter.",
                    theme::dim_style(),
                )),
                Line::default(),
                Line::from(Span::styled(
                    "  Quotes are read-only — nothing moves funds here.",
                    theme::dim_style(),
                )),
            ],
            Some(Err(e)) => vec![
                Line::default(),
                Line::from(Span::styled(format!("  ✗ {e}"), theme::error_style())),
            ],
            Some(Ok(rows)) => {
                let mut lines = vec![Line::default()];
                for (label, value) in rows {
                    let value_style = if value.contains("BTC") {
                        theme::btc_style()
                    } else if label.contains("TOTAL") {
                        theme::header_style()
                    } else {
                        theme::value_style()
                    };
                    lines.push(Line::from(vec![
                        Span::styled(format!("  {label:<28}"), theme::dim_style()),
                        Span::styled(value.clone(), value_style),
                    ]));
                }
                lines
            }
        }
    };
    frame.render_widget(
        Paragraph::new(result_lines)
            .wrap(Wrap { trim: false })
            .block(theme::panel_dim("Quote")),
        result_area,
    );
}

// ---- Help + shared helpers -------------------------------------------------

fn render_help(frame: &mut Frame) {
    let area = centered_rect(frame.area(), 60, 60);
    frame.render_widget(Clear, area);
    let lines = vec![
        Line::default(),
        Line::from(Span::styled("  Global", theme::header_style())),
        help_line("1-4 / Tab", "switch view"),
        help_line("r", "refresh data"),
        help_line("q / Esc / Ctrl-C", "quit"),
        Line::default(),
        Line::from(Span::styled("  Lists", theme::header_style())),
        help_line("j/k or ↑/↓", "navigate"),
        help_line("Enter", "open detail"),
        help_line("n", "cycle network filter (tokens)"),
        Line::default(),
        Line::from(Span::styled("  Quote form", theme::header_style())),
        help_line("↑/↓", "move between fields"),
        help_line("←/→", "change direction/network/token"),
        help_line("digits + .", "edit the amount"),
        help_line("Enter", "fetch the live quote"),
        Line::default(),
        Line::from(Span::styled("  any key to close", theme::dim_style())),
    ];
    frame.render_widget(Paragraph::new(lines).block(theme::panel("Help")), area);
}

fn help_line(keys: &str, action: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("  {keys:<18}"), theme::btc_style()),
        Span::styled(action.to_string(), theme::value_style()),
    ])
}

fn header_row(titles: &[&'static str]) -> Row<'static> {
    Row::new(
        titles
            .iter()
            .map(|t| Cell::from(Span::styled(*t, theme::header_style())))
            .collect::<Vec<_>>(),
    )
}

fn centered_rect(area: Rect, pct_x: u16, pct_y: u16) -> Rect {
    let [_, mid_v, _] = Layout::vertical([
        Constraint::Percentage((100 - pct_y) / 2),
        Constraint::Percentage(pct_y),
        Constraint::Percentage((100 - pct_y) / 2),
    ])
    .areas(area);
    let [_, mid, _] = Layout::horizontal([
        Constraint::Percentage((100 - pct_x) / 2),
        Constraint::Percentage(pct_x),
        Constraint::Percentage((100 - pct_x) / 2),
    ])
    .areas(mid_v);
    mid
}
