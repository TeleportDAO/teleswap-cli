//! TUI application state: data slots, tab/key handling, and async fetches.
//!
//! The event loop (`super::run`) owns the terminal; `App` owns everything
//! else. Fetches run as tokio tasks that report back through an unbounded
//! channel, so the UI never blocks on the network.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::api::models::NetworkAndTokens;
use crate::api::teleswap::TeleswapClient;
use crate::commands::{resolve_token, tokens_on_network};

/// Overview data refreshes on this cadence while the TUI is open.
const AUTO_REFRESH: Duration = Duration::from_secs(60);

/// An async data slot.
#[derive(Debug, Clone)]
pub enum Slot<T> {
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Slot<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Slot::Ready(v) => Some(v),
            _ => None,
        }
    }
}

/// Messages from fetch tasks back to the UI.
pub enum Msg {
    Networks(Result<NetworkAndTokens, String>),
    Fees(Result<Value, String>),
    Quote(Result<Vec<(String, String)>, String>),
}

/// Connection settings captured from the CLI context for fetch tasks.
pub struct Fetcher {
    pub api_url: String,
    pub timeout_secs: u64,
    pub third_party_id: Option<u32>,
}

impl Fetcher {
    fn client(&self) -> Result<TeleswapClient, String> {
        TeleswapClient::new(&self.api_url, self.timeout_secs, self.third_party_id, false)
            .map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Tokens,
    Quote,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Overview, Tab::Tokens, Tab::Quote];

    pub fn title(&self) -> &'static str {
        match self {
            Tab::Overview => "1 Overview",
            Tab::Tokens => "2 Tokens",
            Tab::Quote => "3 Quote",
        }
    }

    fn index(&self) -> usize {
        Tab::ALL.iter().position(|t| t == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Wrap,
    Unwrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteField {
    Direction,
    Network,
    Token,
    Amount,
}

/// State of the interactive quote form.
pub struct QuoteForm {
    pub direction: Direction,
    pub network_idx: usize,
    pub token_idx: usize,
    pub amount: String,
    pub focus: QuoteField,
    pub fetching: bool,
    pub result: Option<Result<Vec<(String, String)>, String>>,
}

impl Default for QuoteForm {
    fn default() -> Self {
        Self {
            direction: Direction::Wrap,
            network_idx: 0,
            token_idx: 0,
            amount: "0.001".into(),
            focus: QuoteField::Amount,
            fetching: false,
            result: None,
        }
    }
}

/// What the event loop should do after a key press.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Continue,
    Quit,
}

pub struct App {
    pub tab: Tab,
    pub testnet: bool,
    pub help_open: bool,

    pub networks: Slot<NetworkAndTokens>,
    pub fees: Slot<Value>,

    pub token_cursor: usize,
    /// None = all networks; Some(name) filters the token table.
    pub token_filter: Option<String>,
    pub quote: QuoteForm,

    pub last_refresh: Option<Instant>,
    fetcher: Arc<Fetcher>,
    tx: UnboundedSender<Msg>,
}

impl App {
    pub fn new(fetcher: Arc<Fetcher>, tx: UnboundedSender<Msg>, tab: Tab, testnet: bool) -> Self {
        Self {
            tab,
            testnet,
            help_open: false,
            networks: Slot::Loading,
            fees: Slot::Loading,
            token_cursor: 0,
            token_filter: None,
            quote: QuoteForm::default(),
            last_refresh: None,
            fetcher,
            tx,
        }
    }

    // ---- data fetching ---------------------------------------------------

    pub fn refresh_all(&mut self) {
        self.networks = Slot::Loading;
        self.fees = Slot::Loading;
        self.last_refresh = Some(Instant::now());

        let (f, tx) = (self.fetcher.clone(), self.tx.clone());
        tokio::spawn(async move {
            let result = match f.client() {
                Ok(client) => client
                    .network_and_tokens()
                    .await
                    .map(|(nt, _)| nt)
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e),
            };
            let _ = tx.send(Msg::Networks(result));
        });
        let (f, tx) = (self.fetcher.clone(), self.tx.clone());
        tokio::spawn(async move {
            let result = match f.client() {
                Ok(client) => client
                    .fee_params("polygon")
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e),
            };
            let _ = tx.send(Msg::Fees(result));
        });
    }

    fn submit_quote(&mut self) {
        let Some(nt) = self.networks.ready() else {
            self.quote.result = Some(Err("network list is still loading — try again".into()));
            return;
        };
        let networks = self.quote_networks();
        let Some(network) = networks.get(self.quote.network_idx).cloned() else {
            self.quote.result = Some(Err("no networks available".into()));
            return;
        };
        let token = self
            .quote_tokens(&network)
            .get(self.quote.token_idx)
            .cloned();
        let token = match token.as_deref() {
            Some("(native)") | None => None,
            Some(sym) => Some(sym.to_string()),
        };
        let amount = self.quote.amount.trim().to_string();
        if amount.is_empty() {
            self.quote.result = Some(Err("enter an amount first".into()));
            return;
        }
        let direction = self.quote.direction;

        // Resolve the token against the cached list up front so errors are
        // immediate and the task needs no shared state.
        let resolved = match resolve_token(nt, &network, token.as_deref(), false) {
            Ok(r) => r,
            Err(e) => {
                self.quote.result = Some(Err(e.to_string()));
                return;
            }
        };
        let input_units = if direction == Direction::Unwrap {
            match crate::amounts::parse_token_amount(&amount, resolved.decimals) {
                Ok(u) => u.to_string(),
                Err(e) => {
                    self.quote.result = Some(Err(e.to_string()));
                    return;
                }
            }
        } else {
            match crate::amounts::parse_btc(&amount) {
                Ok(d) => crate::amounts::format_decimal(d),
                Err(e) => {
                    self.quote.result = Some(Err(e.to_string()));
                    return;
                }
            }
        };

        self.quote.fetching = true;
        self.quote.result = None;
        let (f, tx) = (self.fetcher.clone(), self.tx.clone());
        let symbol = resolved.symbol.clone();
        let decimals = resolved.decimals;
        let contract = resolved.contract_address.clone();
        tokio::spawn(async move {
            let result = fetch_quote_rows(
                &f,
                direction,
                &network,
                contract,
                &symbol,
                decimals,
                &input_units,
            )
            .await;
            let _ = tx.send(Msg::Quote(result));
        });
    }

    // ---- derived data ----------------------------------------------------

    /// Target networks available for quoting, from live data.
    pub fn quote_networks(&self) -> Vec<String> {
        let Some(nt) = self.networks.ready() else {
            return Vec::new();
        };
        let mut names: Vec<String> = nt.target_networks.iter().map(|n| n.name.clone()).collect();
        names.sort();
        names.dedup();
        names
    }

    /// Token choices for a network: "(native)" plus live symbols.
    pub fn quote_tokens(&self, network: &str) -> Vec<String> {
        let mut out = vec!["(native)".to_string()];
        if let Some(nt) = self.networks.ready() {
            let mut symbols: Vec<String> = tokens_on_network(nt, network)
                .iter()
                .filter_map(|t| t.symbol.clone())
                .collect();
            symbols.sort();
            symbols.dedup();
            out.extend(symbols);
        }
        out
    }

    /// Networks present in the token table's source data.
    pub fn token_networks(&self) -> Vec<String> {
        self.quote_networks()
    }

    /// Rows for the token table under the current filter.
    pub fn token_rows(&self) -> Vec<[String; 5]> {
        let Some(nt) = self.networks.ready() else {
            return Vec::new();
        };
        let networks = match &self.token_filter {
            Some(n) => vec![n.clone()],
            None => self.token_networks(),
        };
        let mut rows = Vec::new();
        for net in networks {
            for t in tokens_on_network(nt, &net) {
                rows.push([
                    net.clone(),
                    t.symbol.clone().unwrap_or_default(),
                    t.name.clone().unwrap_or_default(),
                    t.decimal.map(|d| d.to_string()).unwrap_or_default(),
                    t.coin
                        .as_ref()
                        .and_then(|c| c.price_usd.clone())
                        .map(|p| format!("${p}"))
                        .unwrap_or_else(|| "-".into()),
                ]);
            }
        }
        rows
    }

    /// The BTC USD price from the cached token data.
    pub fn btc_price(&self) -> Option<String> {
        let nt = self.networks.ready()?;
        nt.pairs.iter().find_map(|p| {
            [&p.source_token, &p.target_token]
                .into_iter()
                .flatten()
                .find_map(|t| {
                    let coin = t.coin.as_ref()?;
                    if coin.slug.as_deref() == Some("BTC") {
                        coin.price_usd.clone()
                    } else {
                        None
                    }
                })
        })
    }

    // ---- message + key handling -------------------------------------------

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Networks(r) => {
                self.networks = match r {
                    Ok(v) => Slot::Ready(v),
                    Err(e) => Slot::Failed(e),
                }
            }
            Msg::Fees(r) => {
                self.fees = match r {
                    Ok(v) => Slot::Ready(v),
                    Err(e) => Slot::Failed(e),
                }
            }
            Msg::Quote(r) => {
                self.quote.fetching = false;
                self.quote.result = Some(r);
            }
        }
    }

    /// Auto-refresh tick from the event loop.
    pub fn on_tick(&mut self) {
        if self
            .last_refresh
            .is_none_or(|at| at.elapsed() >= AUTO_REFRESH)
        {
            self.refresh_all();
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Action {
        // Ctrl-C always quits.
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Action::Quit;
        }
        if self.help_open {
            self.help_open = false;
            return Action::Continue;
        }
        // Amount editing captures printable characters first.
        if self.tab == Tab::Quote && self.quote.focus == QuoteField::Amount {
            match key.code {
                KeyCode::Char(c) if c.is_ascii_digit() => {
                    self.quote.amount.push(c);
                    return Action::Continue;
                }
                KeyCode::Char('.') if !self.quote.amount.contains('.') => {
                    self.quote.amount.push('.');
                    return Action::Continue;
                }
                KeyCode::Backspace => {
                    self.quote.amount.pop();
                    return Action::Continue;
                }
                _ => {}
            }
        }

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Action::Quit,
            KeyCode::Char('?') => self.help_open = true,
            KeyCode::Char('r') => self.refresh_all(),
            KeyCode::Char('1') => self.tab = Tab::Overview,
            KeyCode::Char('2') => self.tab = Tab::Tokens,
            KeyCode::Char('3') => self.tab = Tab::Quote,
            KeyCode::Tab => {
                let next = (self.tab.index() + 1) % Tab::ALL.len();
                self.tab = Tab::ALL[next];
            }
            KeyCode::BackTab => {
                let prev = (self.tab.index() + Tab::ALL.len() - 1) % Tab::ALL.len();
                self.tab = Tab::ALL[prev];
            }
            _ => self.on_tab_key(key),
        }
        Action::Continue
    }

    fn on_tab_key(&mut self, key: KeyEvent) {
        match self.tab {
            Tab::Tokens => {
                let len = self.token_rows().len();
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        if len > 0 && self.token_cursor + 1 < len {
                            self.token_cursor += 1;
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.token_cursor = self.token_cursor.saturating_sub(1);
                    }
                    KeyCode::Char('n') => {
                        // Cycle: All -> each network -> All.
                        let nets = self.token_networks();
                        self.token_filter = match &self.token_filter {
                            None => nets.first().cloned(),
                            Some(cur) => {
                                let idx = nets.iter().position(|n| n == cur);
                                match idx {
                                    Some(i) if i + 1 < nets.len() => Some(nets[i + 1].clone()),
                                    _ => None,
                                }
                            }
                        };
                        self.token_cursor = 0;
                    }
                    _ => {}
                }
            }
            Tab::Quote => self.on_quote_key(key),
            Tab::Overview => {}
        }
    }

    fn on_quote_key(&mut self, key: KeyEvent) {
        const FIELDS: [QuoteField; 4] = [
            QuoteField::Direction,
            QuoteField::Network,
            QuoteField::Token,
            QuoteField::Amount,
        ];
        let idx = FIELDS
            .iter()
            .position(|f| *f == self.quote.focus)
            .unwrap_or(3);
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.quote.focus = FIELDS[(idx + 1) % FIELDS.len()];
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.quote.focus = FIELDS[(idx + FIELDS.len() - 1) % FIELDS.len()];
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char('h') | KeyCode::Char('l') => {
                let forward = matches!(key.code, KeyCode::Right | KeyCode::Char('l'));
                self.cycle_quote_field(forward);
            }
            KeyCode::Enter => self.submit_quote(),
            _ => {}
        }
    }

    fn cycle_quote_field(&mut self, forward: bool) {
        match self.quote.focus {
            QuoteField::Direction => {
                self.quote.direction = match self.quote.direction {
                    Direction::Wrap => Direction::Unwrap,
                    Direction::Unwrap => Direction::Wrap,
                };
                self.quote.result = None;
            }
            QuoteField::Network => {
                let len = self.quote_networks().len();
                if len > 0 {
                    self.quote.network_idx = cycle(self.quote.network_idx, len, forward);
                    self.quote.token_idx = 0;
                    self.quote.result = None;
                }
            }
            QuoteField::Token => {
                let networks = self.quote_networks();
                if let Some(net) = networks.get(self.quote.network_idx) {
                    let len = self.quote_tokens(net).len();
                    if len > 0 {
                        self.quote.token_idx = cycle(self.quote.token_idx, len, forward);
                        self.quote.result = None;
                    }
                }
            }
            QuoteField::Amount => {}
        }
    }
}

fn cycle(current: usize, len: usize, forward: bool) -> usize {
    if forward {
        (current + 1) % len
    } else {
        (current + len - 1) % len
    }
}

/// Fetch a quote and shape it into display rows (label, value).
async fn fetch_quote_rows(
    fetcher: &Fetcher,
    direction: Direction,
    network: &str,
    contract: Option<String>,
    symbol: &str,
    decimals: u32,
    amount: &str,
) -> Result<Vec<(String, String)>, String> {
    let client = fetcher.client()?;
    match direction {
        Direction::Wrap => {
            let (estimate, _) = client
                .wrap_estimate(amount, network, contract.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            let q = crate::commands::quote::WrapQuote {
                estimate,
                raw: Value::Null,
                token: crate::commands::ResolvedToken {
                    contract_address: contract,
                    symbol: symbol.to_string(),
                    decimals,
                },
                amount_btc: amount.to_string(),
            };
            Ok(crate::commands::quote::wrap_quote_pairs(&q, network)
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect())
        }
        Direction::Unwrap => {
            let mut exchange_info = serde_json::json!({
                "inputAmount": amount,
                "isFixedToken": true,
            });
            if let Some(ref addr) = contract {
                exchange_info["inputToken"] = serde_json::json!(addr);
            }
            let (estimate, _) = client
                .unwrap_estimate(exchange_info.clone(), network)
                .await
                .map_err(|e| e.to_string())?;
            let q = crate::commands::quote::UnwrapQuote {
                estimate,
                raw: Value::Null,
                token: crate::commands::ResolvedToken {
                    contract_address: contract,
                    symbol: symbol.to_string(),
                    decimals,
                },
                input_amount: amount.to_string(),
                exchange_info,
            };
            Ok(crate::commands::quote::unwrap_quote_pairs(&q, network)
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect())
        }
    }
}
