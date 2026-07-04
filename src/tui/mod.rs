//! Full-screen interactive dashboard (`teleswap tui`), styled in TeleSwap's
//! brand palette: overview (network stats), tokens, and a live
//! quote explorer. Strictly read-only — no keys, no signing, no sending.

pub mod app;
pub mod theme;
pub mod views;

use std::io::IsTerminal;
use std::sync::Arc;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyEventKind};
use tokio::sync::mpsc;

use crate::AppContext;
use crate::errors::{Result, TeleswapError};
use app::{Action, App, Fetcher, Msg, Tab};

/// Initial view selection for `teleswap tui [VIEW]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum TuiView {
    #[default]
    Overview,
    Tokens,
    Quote,
}

impl From<TuiView> for Tab {
    fn from(view: TuiView) -> Self {
        match view {
            TuiView::Overview => Tab::Overview,
            TuiView::Tokens => Tab::Tokens,
            TuiView::Quote => Tab::Quote,
        }
    }
}

pub async fn run(ctx: &AppContext, view: TuiView) -> Result<()> {
    if !std::io::stdout().is_terminal() {
        return Err(TeleswapError::Validation(
            "the TUI requires an interactive terminal; \
             use `teleswap <command> -o json` for machine output"
                .into(),
        ));
    }
    let fetcher = Arc::new(Fetcher {
        api_url: ctx.api_url.clone(),
        timeout_secs: ctx.timeout_secs,
        third_party_id: ctx.third_party_id,
    });
    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();
    let mut app = App::new(fetcher, tx, view.into(), ctx.testnet);
    app.refresh_all();

    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut app, &mut rx).await;
    ratatui::restore();
    result
}

async fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    rx: &mut mpsc::UnboundedReceiver<Msg>,
) -> Result<()> {
    loop {
        while let Ok(msg) = rx.try_recv() {
            app.on_msg(msg);
        }
        app.on_tick();
        terminal
            .draw(|frame| views::render(app, frame))
            .map_err(|e| TeleswapError::Io(std::io::Error::other(e)))?;

        // Short poll keeps the UI responsive to fetch results while fetch
        // tasks run on other tokio workers.
        if event::poll(Duration::from_millis(120)).map_err(std::io::Error::other)?
            && let Event::Key(key) = event::read().map_err(std::io::Error::other)?
            && key.kind != KeyEventKind::Release
            && app.on_key(key) == Action::Quit
        {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::app::{App, Direction, Fetcher, Msg, QuoteField, Tab};
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};

    fn fixture(name: &str) -> serde_json::Value {
        let raw = std::fs::read_to_string(format!(
            "{}/tests/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        serde_json::from_str::<serde_json::Value>(&raw).unwrap()["data"].clone()
    }

    fn loaded_app() -> App {
        let (tx, _rx) = mpsc::unbounded_channel();
        let fetcher = Arc::new(Fetcher {
            api_url: "http://127.0.0.1:1".into(),
            timeout_secs: 1,
            third_party_id: None,
        });
        let mut app = App::new(fetcher, tx, Tab::Overview, false);
        app.on_msg(Msg::Networks(Ok(serde_json::from_value(fixture(
            "networks_and_tokens",
        ))
        .unwrap())));
        app.on_msg(Msg::Fees(Ok(fixture("fee_params_polygon"))));
        // Mark data as fresh so render-time ticks never re-trigger fetches
        // (spawning requires a tokio runtime that sync tests don't have).
        app.last_refresh = Some(std::time::Instant::now());
        app
    }

    fn draw(app: &App) -> String {
        let backend = TestBackend::new(130, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| views::render(app, f)).unwrap();
        format!("{:?}", terminal.backend().buffer())
    }

    #[test]
    fn overview_renders_price_networks_and_fees() {
        let app = loaded_app();
        let screen = draw(&app);
        assert!(screen.contains("TeleSwap"), "brand title missing");
        assert!(screen.contains("per BTC"), "BTC price panel missing");
        assert!(screen.contains("polygon"), "networks table missing");
        assert!(screen.contains("Fees — polygon"), "fee panel missing");
        assert!(screen.contains("mainnet"), "environment label missing");
        assert!(!screen.contains("Lockers"), "lockers feature was removed");
    }

    #[test]
    fn tokens_view_filters_by_network() {
        let mut app = loaded_app();
        app.on_key(KeyEvent::from(KeyCode::Char('2')));
        let all_rows = app.token_rows().len();
        assert!(all_rows > 5, "expected tokens across networks");
        // Cycle to the first network filter.
        app.on_key(KeyEvent::from(KeyCode::Char('n')));
        assert!(app.token_filter.is_some());
        assert!(app.token_rows().len() < all_rows);
        let screen = draw(&app);
        assert!(screen.contains("Tokens —"));
    }

    #[test]
    fn quote_form_edits_and_validates_offline() {
        let mut app = loaded_app();
        app.on_key(KeyEvent::from(KeyCode::Char('3')));
        assert_eq!(app.tab, Tab::Quote);
        assert_eq!(app.quote.focus, QuoteField::Amount);

        // Editing the amount: append digits, one dot only, backspace works.
        app.quote.amount.clear();
        for c in ['0', '.', '0', '.', '1'] {
            app.on_key(KeyEvent::from(KeyCode::Char(c)));
        }
        assert_eq!(app.quote.amount, "0.01");
        app.on_key(KeyEvent::from(KeyCode::Backspace));
        assert_eq!(app.quote.amount, "0.0");

        // Field navigation + direction toggle.
        app.on_key(KeyEvent::from(KeyCode::Up)); // -> Token
        app.on_key(KeyEvent::from(KeyCode::Up)); // -> Network
        app.on_key(KeyEvent::from(KeyCode::Up)); // -> Direction
        assert_eq!(app.quote.focus, QuoteField::Direction);
        app.on_key(KeyEvent::from(KeyCode::Right));
        assert_eq!(app.quote.direction, Direction::Unwrap);

        let screen = draw(&app);
        assert!(screen.contains("Get a quote"));
        assert!(screen.contains("Unwrap"));
        assert!(screen.contains("nothing moves funds"));
    }

    #[test]
    fn help_overlay_toggles() {
        let mut app = loaded_app();
        app.on_key(KeyEvent::from(KeyCode::Char('?')));
        assert!(app.help_open);
        let screen = draw(&app);
        assert!(screen.contains("Help"));
        assert!(screen.contains("cycle network filter"));
        app.on_key(KeyEvent::from(KeyCode::Char('x')));
        assert!(!app.help_open);
    }

    #[test]
    fn q_quits_and_error_slots_render() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let fetcher = Arc::new(Fetcher {
            api_url: "http://127.0.0.1:1".into(),
            timeout_secs: 1,
            third_party_id: None,
        });
        let mut app = App::new(fetcher, tx, Tab::Overview, true);
        app.last_refresh = Some(std::time::Instant::now());
        app.on_msg(Msg::Networks(Err("boom: api down".into())));
        app.on_msg(Msg::Fees(Err("boom".into())));
        let screen = draw(&app);
        assert!(screen.contains("boom"), "errors must surface");
        assert!(screen.contains("TESTNET"), "testnet label expected");
        assert_eq!(app.on_key(KeyEvent::from(KeyCode::Char('q'))), Action::Quit);
    }
}
