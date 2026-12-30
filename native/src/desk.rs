mod addresses;
mod ashares;
mod assistant;
mod capital;
mod chain;
mod funds;
mod history;
mod home;
mod listed;
mod personal;
mod positions;
mod remote_control;
mod share_swap;
mod ticket;
mod tools;
mod trade_activity;
mod updater;
use crate::{
    book::{fmt, number, share, Book, Kind, Order},
    center::Reply,
    chart,
    indicators::{Indicators, LABELS},
    market::{self, ashare, Bar, Level, Tick, ASHARE, BARS, SOURCES},
    screener::View,
    session::{Account, Fill, Item, Operation, Session},
    store::Store,
    time_label, MainWindow, Row,
};
use anyhow::{bail, ensure, Context, Result};
use rust_decimal::Decimal as D;
use slint::{ModelRc, SharedString, VecModel};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    time::{Duration, Instant},
};

fn model<T: 'static + Clone>(data: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(data)).into()
}
fn strings<const N: usize>(v: [&str; N]) -> ModelRc<SharedString> {
    model(v.map(Into::into).to_vec())
}
fn optional(v: SharedString) -> Result<Option<D>> {
    if v.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(number(&v)?))
    }
}
fn row(item: &Item) -> Row {
    Row {
        key: item.id.clone().into(),
        name: item.title.clone().into(),
        meta: item.caption.clone().into(),
        value: item.value.clone().into(),
        detail: item.detail.clone().into(),
        up: item.gain,
        ..Default::default()
    }
}
fn share_turnover(n: f64) -> String {
    if n >= 1e8 {
        format!("{:.2}亿元", n / 1e8)
    } else if n >= 1e4 {
        format!("{:.2}万元", n / 1e4)
    } else {
        format!("{n:.0}元")
    }
}
fn turnover(n: f64) -> String {
    if n >= 1e9 {
        format!("{:.2}B", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.2}M", n / 1e6)
    } else if n >= 1000. {
        format!("{:.1}K", n / 1e3)
    } else {
        format!("{n:.4}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

enum Update {
    Listed(
        u64,
        crate::derivatives::catalog::Market,
        Result<crate::derivatives::catalog::Batch>,
    ),
    Shares(Result<ashare::Batch>),
    Prices(usize, Result<Vec<Tick>>),
    Classes(Result<market::ContractCatalog>),
    SpotClasses(Result<market::SpotCatalog>),
    Curve(u64, Result<Vec<(i64, D)>>),
    Candles(String, i32, Result<Vec<Bar>>),
    Fills(u64, Vec<Fill>),
    Depth(String, Result<Vec<Level>>),
    Login(Result<(Session, Account)>),
    Center(u64, Result<Reply>),
    Logout(Result<()>),
    Rate(Result<D>),
    Unread(u64, u64),
    Account(Result<Account>, Vec<String>),
    Trade(Result<()>, String, bool, bool),
    News(u64, String, Result<(String, Vec<crate::news::Article>)>),
}
enum Prompt {
    Listed(Box<listed::Review>),
    Capital(Box<capital::Adjustment>),
    Share(Box<share_swap::Quote>),
    Utility(Box<tools::Approval>),
    InstallUpdate,
    Ai(Box<assistant::Permit>, u8),
    AiDelete(usize),
    EnableHigh,
    Risk(ticket::Ready),
    Entry(ticket::Ready),
    Position(positions::Draft),
    Cancel { id: String, account: String },
    Restore(std::path::PathBuf),
    Reset,
    ResetServer,
    Logout,
    EditStops(positions::Draft),
}
#[derive(Clone)]
struct NewsCache {
    fetched: Instant,
    updated: i64,
    provider: String,
    articles: std::result::Result<Vec<crate::news::Article>, String>,
}
const NEWS_TTL: Duration = Duration::from_secs(600);
pub struct Desk {
    tools: tools::Tools,
    home: home::Home,
    chain: chain::Panel,
    funds: funds::Funds,
    addresses: addresses::Panel,
    personal: personal::Personal,
    updater: updater::Updater,
    remote: remote_control::Control,
    ai: assistant::Assistant,
    store: Store,
    book: Book,
    session: Option<Session>,
    account: Account,
    ticks: HashMap<usize, Vec<Tick>>,
    shares: ashares::Scanner,
    share_swap: share_swap::Panel,
    listed: listed::Panel,
    selected: String,
    stars: HashSet<String>,
    contract_sizes: HashMap<String, D>,
    contract_rules: HashMap<String, market::ContractRule>,
    rules_at: Option<Instant>,
    classes: HashMap<String, bool>,
    classes_at: Instant,
    spot_at: Instant,
    spot_rules: HashMap<String, market::SpotRule>,
    spot_received: Option<Instant>,
    sample_at: Instant,
    remote_samples: Vec<(i64, D)>,
    curve_request: u64,
    curve_at: Instant,
    views: [View; SOURCES.len()],
    received: HashMap<usize, Instant>,
    last_ws: Option<Instant>,
    loading: HashSet<usize>,
    feed: Sender<Update>,
    updates: Receiver<Update>,
    epoch: Arc<AtomicU64>,
    tx: Sender<(String, D)>,
    rx: Receiver<(String, D)>,
    bars: Vec<Bar>,
    fill_request: u64,
    plot_dirty: std::cell::Cell<bool>,
    indicators: Indicators,
    count: usize,
    offset: usize,
    refresh_at: Instant,
    details_at: Instant,
    sync_at: Instant,
    backup_at: Instant,
    flash_at: Instant,
    prompt: Option<Prompt>,
    archives: Vec<std::path::PathBuf>,
    busy: bool,
    panel_epoch: u64,
    hide_at: Option<Instant>,
    confirm_at: Instant,
    confirm_after: Instant,
    account_at: Option<Instant>,
    fx: Option<(D, i64)>,
    fx_due: Instant,
    fx_pending: bool,
    fx_failed: bool,
    news_enabled: bool,
    news_cache: HashMap<String, NewsCache>,
    news_loading: bool,
    news_request: u64,
}
impl Desk {
    pub fn new(store: Store, ui: &MainWindow) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (feed, updates) = mpsc::channel();
        let book = store.get("book")?.context("账本不存在")?;
        let stars = store.get("stars")?.unwrap_or_default();
        let news_enabled = store.get::<bool>("news-enabled")?.unwrap_or(true);
        let classes = store.get("okx-instrument-classes")?.unwrap_or_default();
        let saved = store.get::<Vec<View>>("market-views")?.unwrap_or_default();
        let views = std::array::from_fn(|src| {
            saved
                .get(src)
                .copied()
                .filter(|view| view.valid(src))
                .unwrap_or_default()
        });
        let lang = store.get::<i32>("language")?.unwrap_or_default();
        ui.set_language(lang.clamp(0, 3));
        ui.set_sources(strings(SOURCES));
        ui.set_times(strings(BARS));
        ui.set_light(store.get("light")?.unwrap_or(false));
        ui.set_show_test(store.get::<bool>("show-test-balances")?.unwrap_or(false));
        ui.set_home_all(store.get::<bool>("home-all-assets")?.unwrap_or(false));
        ui.set_host(store.get::<String>("server")?.unwrap_or_default().into());
        ui.set_currency(store.get::<i32>("quote")?.unwrap_or(0).clamp(0, 2));
        let fx = store.get::<(D, i64)>("usd-cny")?.filter(|(rate, ts)| {
            *rate > D::ZERO && *rate <= D::from(100) && *ts <= crate::book::now()
        });
        let mut ticks = HashMap::new();
        for i in 0..SOURCES.len() {
            if let Some(mut list) = store.get::<Vec<Tick>>(&format!("cache-{i}"))? {
                list.retain(|t| {
                    t.source == i
                        && t.key.starts_with(&format!("{i}:"))
                        && (i != ASHARE || ashare::valid(t))
                });
                ticks.insert(i, list);
            }
        }
        let time = Instant::now();
        let indicators = store
            .get::<Indicators>("chart-indicators")?
            .filter(Indicators::valid)
            .unwrap_or_default();
        let mut d = Self {
            tools: tools::Tools::load(&store)?,
            home: home::Home::load(&store),
            chain: chain::Panel::init(&store),
            funds: funds::Funds::default(),
            addresses: addresses::Panel::init(&store),
            personal: Default::default(),
            updater: Default::default(),
            remote: Default::default(),
            ai: assistant::Assistant::default(),
            indicators,
            store,
            book,
            stars,
            classes,
            contract_sizes: HashMap::new(),
            contract_rules: HashMap::new(),
            rules_at: None,
            classes_at: time,
            spot_at: time,
            spot_rules: HashMap::new(),
            spot_received: None,
            sample_at: time,
            remote_samples: Vec::new(),
            curve_request: 0,
            curve_at: time,
            views,
            shares: ashares::Scanner::new(ticks.get(&ASHARE).is_some_and(|v| !v.is_empty())),
            share_swap: Default::default(),
            listed: Default::default(),
            ticks,
            selected: String::new(),
            session: None,
            account: Account::default(),
            received: HashMap::new(),
            last_ws: None,
            loading: HashSet::new(),
            feed,
            updates,
            tx,
            rx,
            epoch: Arc::new(AtomicU64::new(0)),
            bars: vec![],
            fill_request: 0,
            plot_dirty: Default::default(),
            count: if ui.get_desktop() { 88 } else { 52 },
            offset: 0,
            refresh_at: time,
            details_at: time,
            sync_at: time,
            backup_at: time,
            flash_at: time,
            prompt: None,
            archives: vec![],
            busy: false,
            panel_epoch: 0,
            hide_at: None,
            confirm_at: time,
            confirm_after: time,
            account_at: None,
            fx,
            fx_due: time,
            fx_pending: false,
            fx_failed: false,
            news_enabled,
            news_cache: HashMap::new(),
            news_loading: false,
            news_request: 0,
        };
        d.updater.init(ui, &d.store);
        ui.set_news_enabled(news_enabled);
        ui.set_news_loading(false);
        let mut remote = std::mem::take(&mut d.remote);
        remote.init(&d, ui)?;
        d.remote = remote;
        d.show_indicators(ui);
        d.default_tick(ui);
        d.personal_init(ui)?;
        d.render(ui);
        Ok(d)
    }
    fn set_busy(&mut self, ui: &MainWindow, v: bool) {
        self.busy = v;
        ui.set_busy(v);
    }
    pub fn note(&mut self, ui: &MainWindow, text: impl ToString) {
        self.flash_at = Instant::now();
        ui.set_flash(text.to_string().into());
    }
    fn tick(&self) -> Option<&Tick> {
        self.find(&self.selected)
    }
    fn find(&self, key: &str) -> Option<&Tick> {
        self.ticks
            .get(&key.split_once(':')?.0.parse::<usize>().ok()?)?
            .iter()
            .find(|t| t.key == key)
    }
    fn name(&self, key: &str) -> String {
        if let Some(symbol) = key.strip_prefix("D:") {
            return symbol.replace(':', " · ");
        }
        if let Some(k) = share::underlying(key) {
            return format!("{} · 合约", self.name(k));
        }
        if share::is_stock(key) {
            return self.find(key).map_or_else(
                || share::token(key),
                |t| format!("{} · {}", t.label, share::token(key)),
            );
        }
        self.find(key)
            .map(|t| t.label.clone())
            .unwrap_or_else(|| key.to_string())
    }
    fn fresh(&self, t: &Tick) -> bool {
        if t.source == ASHARE && t.key != self.selected {
            return self.held_share_fresh(&t.key);
        }
        self.received
            .get(&t.source)
            .is_some_and(|x| x.elapsed().as_secs() < 25)
            || (self.selected == t.key && self.last_ws.is_some_and(|x| x.elapsed().as_secs() < 12))
    }
    fn current(&self, key: &str) -> Result<&Tick> {
        self.find(key)
            .filter(|t| self.fresh(t))
            .context(if key.starts_with("5:") {
                "等待 A 股行情刷新"
            } else {
                "报价缺失或已过期，请刷新后再交易"
            })
    }
    fn persist(&mut self, mut b: Book) -> Result<()> {
        b.sample_equity(crate::book::now());
        self.personal.save_book(&self.store, &b)?;
        self.book = b;
        self.plot_dirty.set(true);
        Ok(())
    }
    fn default_tick(&mut self, ui: &MainWindow) {
        let src = ui.get_source() as usize;
        let key = self
            .ticks
            .get(&src)
            .and_then(|list| {
                list.iter()
                    .find(|t| t.label.starts_with("BTC/"))
                    .or_else(|| list.first())
            })
            .map(|t| t.key.clone())
            .unwrap_or_default();
        self.choose(ui, key);
    }
    fn clear_order(ui: &MainWindow) {
        ui.set_pad_target("".into());
        ui.set_unit_picker(false);
        ui.set_order_unit(i32::from(ui.get_mode() >= 2));
        ui.set_sell_spot(false);
        if ui.get_source() == 1 && ui.get_mode() == 1 {
            ui.set_limit_order(false);
        }
        ui.set_quantity("".into());
        ui.set_tp("".into());
        ui.set_sl("".into());
        ui.set_limit_price("".into());
        ui.set_amount("".into());
        if ui.get_high_leverage() {
            ui.set_gear("5".into());
        }
        ui.set_high_leverage(false);
    }
    fn choose(&mut self, ui: &MainWindow, key: String) {
        self.clear_share_swap(ui);
        let tag = self.epoch.fetch_add(1, Ordering::Relaxed) + 1;
        if self.selected != key {
            self.news_request = self.news_request.wrapping_add(1);
            self.news_loading = false;
            if key.starts_with("5:") {
                self.received.remove(&ASHARE);
                self.refresh_at = Instant::now();
            }
        }
        self.selected = key;
        self.refresh_fills();
        self.last_ws = None;
        self.offset = 0;
        self.bars.clear();
        self.ai.bars_at = None;
        Self::clear_order(ui);
        self.restore_unit(ui);
        ui.set_levels(model(vec![]));
        self.details_at = Instant::now();
        if let Some(t) = self.tick() {
            self.bars = self
                .store
                .get(&format!("bars-{}-{}", t.key, ui.get_period()))
                .ok()
                .flatten()
                .unwrap_or_default();
        }
        if let Some(t) = self.tick() {
            market::subscribe(t.clone(), self.epoch.clone(), tag, self.tx.clone());
        }
        self.plot(ui);
    }
    fn plot(&self, ui: &MainWindow) {
        self.plot_dirty.set(false);
        let contract = self
            .share_contract(ui)
            .then(|| share::contract(&self.selected));
        let overlay = if let Some(session) = &self.session {
            chart::Overlay::connected(&self.account, &self.selected, session.mode >= 2)
        } else {
            let market = contract.as_deref().unwrap_or(&self.selected);
            let rate = if share::quote_key(market).is_some() {
                self.share_rate().ok()
            } else {
                Some(D::ONE)
            };
            chart::Overlay::local(&self.book, market, rate)
        };
        chart::draw(
            ui,
            &self.bars,
            self.count,
            self.offset,
            &self.indicators,
            &overlay,
        );
    }
    // Optional chart data must never block trading or invalidate an account snapshot.
    fn refresh_fills(&mut self) {
        self.fill_request = self.fill_request.wrapping_add(1);
        let Some(session) = self.session.as_ref().filter(|s| s.mode >= 2) else {
            return;
        };
        self.account.fills.retain(|f| f.market == self.selected);
        if !self.selected.starts_with("0:") && !self.selected.starts_with("1:") {
            return;
        }
        let session = session.clone();
        let market = self.selected.clone();
        let tag = self.fill_request;
        let sender = self.feed.clone();
        std::thread::spawn(move || {
            if let Ok(fills) = session.recent_fills(&market) {
                let _ = sender.send(Update::Fills(tag, fills));
            }
        });
    }
    fn show_indicators(&self, ui: &MainWindow) {
        ui.set_layers(model(self.indicators.enabled.to_vec()));
        ui.set_parameters(model(
            LABELS
                .iter()
                .enumerate()
                .map(|(i, name)| Row {
                    name: (*name).into(),
                    value: self.indicators.display(i).into(),
                    flag: self.indicators.enabled[match i {
                        0 | 1 => 0,
                        2 | 3 => 1,
                        4 | 5 => 2,
                        _ => 5,
                    }],
                    ..Default::default()
                })
                .collect(),
        ));
    }
    fn choose_price(&self, ui: &MainWindow, ratio: f64) -> Result<()> {
        ensure!(
            !(ui.get_mode() == 1 && ui.get_source() == 1
                || ui.get_mode() == 0 && ui.get_sell_spot()),
            "此现货操作仅支持市价"
        );
        ensure!(ui.get_page() == 1 && !self.bars.is_empty(), "等待 K 线数据");
        let y = (ratio * 448. - 12.) / 320.;
        if !(0.0..=1.0).contains(&y) {
            return Ok(());
        }
        let top = ui.get_chart_top().parse::<f64>()?;
        let bottom = ui.get_chart_bottom().parse::<f64>()?;
        let value = number(format!("{:.12}", top + (bottom - top) * y).as_str())?;
        let value = if self.share_contract(ui) {
            share::price(value, self.share_market()?.1)?
        } else {
            value
        };
        ui.set_limit_price(value.normalize().to_string().into());
        ui.set_limit_order(true);
        Ok(())
    }
    pub fn adjust(&mut self, ui: &MainWindow, zoom: i32, pan: f32) {
        self.count = (self.count as i32 - zoom * 12).clamp(16, 148) as usize;
        self.offset = (self.offset as i32 + (self.count as f32 * pan).round() as i32)
            .clamp(0, self.bars.len().saturating_sub(self.count) as i32)
            as usize;
        self.plot(ui);
    }
    fn fetch(&mut self, src: usize) {
        if self.loading.insert(src) {
            let sender = self.feed.clone();
            if src == ASHARE {
                let selected = self.selected.clone();
                let holdings = self
                    .held_share_keys()
                    .map(str::to_owned)
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>();
                let stars = self
                    .stars
                    .iter()
                    .filter(|s| s.starts_with("5:"))
                    .cloned()
                    .collect::<Vec<_>>();
                std::thread::spawn(move || {
                    let _ = sender.send(Update::Prices(
                        ASHARE,
                        ashare::priority_with_holdings(&selected, &holdings, &stars),
                    ));
                });
                return;
            }
            std::thread::spawn(move || {
                let _ = sender.send(Update::Prices(src, market::quotes(src)));
            });
        }
    }
    fn fetch_detail(&mut self, ui: &MainWindow) {
        let Some(t) = self.tick().cloned() else {
            return;
        };
        let period = ui.get_period();
        self.details_at = Instant::now() + Duration::from_secs(15);
        let sender = self.feed.clone();
        let other = self.feed.clone();
        let instrument = t.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Update::Candles(
                t.key.clone(),
                period,
                market::candles(&t, period as usize),
            ));
        });
        std::thread::spawn(move || {
            let _ = other.send(Update::Depth(
                instrument.key.clone(),
                market::depth(&instrument),
            ));
        });
    }
    fn clear_remote_curve(&mut self) {
        self.curve_request = self.curve_request.wrapping_add(1);
        self.remote_samples.clear();
        self.curve_at = Instant::now();
    }
    fn update_equity(&mut self, ui: &MainWindow, time: Instant) -> Result<()> {
        if time >= self.sample_at && self.personal.writer() {
            self.sample_at = time + Duration::from_secs(300);
            if self.book.positions.iter().all(|p| {
                self.current(share::underlying(&p.order.market).unwrap_or(&p.order.market))
                    .is_ok()
            }) {
                self.persist(self.book.clone())?;
            }
        }
        if (matches!(ui.get_page(), 0 | 3) || ui.get_valuation_open())
            && ui.get_mode() == 1
            && time >= self.curve_at
        {
            let Some(session) = self.session.clone() else {
                return Ok(());
            };
            let range = ["1d", "7d", "30d", "90d", "1y"][ui.get_curve_range() as usize];
            self.curve_at = time + Duration::from_secs(60);
            self.curve_request = self.curve_request.wrapping_add(1);
            let tag = self.curve_request;
            let sender = self.feed.clone();
            std::thread::spawn(move || {
                let _ = sender.send(Update::Curve(tag, session.equity_history(range)));
            });
        }
        Ok(())
    }
    fn sync(&mut self, ui: &MainWindow) -> Result<()> {
        if self.busy {
            return Ok(());
        }
        let Some(session) = self.session.clone() else {
            return Ok(());
        };
        let ids = self.store.unresolved()?;
        let tag = self.panel_epoch;
        let sender = self.feed.clone();
        self.set_busy(ui, true);
        self.sync_at = Instant::now() + Duration::from_secs(30);
        std::thread::spawn(move || {
            let mut found = vec![];
            for (id, m) in ids {
                if session.find_order(&id, &m).unwrap_or(false) {
                    found.push(id);
                }
            }
            let _ = sender.send(Update::Account(session.account(), found));
            if session.mode == 1 {
                if let Ok(data) = session.call("/notifications/unread-count", None) {
                    if let Some(count) = data["unreadCount"].as_u64() {
                        let _ = sender.send(Update::Unread(tag, count));
                    }
                }
            }
        });
        Ok(())
    }
    fn on_markets(&mut self, ui: &MainWindow, src: usize, values: Vec<Tick>) -> Result<()> {
        if src == ASHARE {
            self.mark_shares(&values)?;
            let choose = ui.get_source() == ASHARE as i32
                && self.tick().is_none()
                && self.book.share_available(&self.selected, true).is_zero();
            let updated: Vec<_> = values.iter().map(|t| t.key.clone()).collect();
            let list = self.ticks.entry(src).or_default();
            ashare::merge(list, values);
            if choose {
                self.default_tick(ui);
            }
            if updated.contains(&self.selected) {
                self.received.insert(src, Instant::now());
            }
            return Ok(());
        }
        self.check_alerts(ui, values.iter().map(|t| (t.key.as_str(), t.price)));
        if self.personal.writer() {
            let mut b = self.book.clone();
            for tick in &values {
                if b.positions.iter().any(|p| p.order.market == tick.key)
                    || b.pending.iter().any(|o| o.market == tick.key)
                {
                    b.mark(&tick.key, tick.price)?;
                }
            }
            if !b.positions.is_empty() || b.history.len() != self.book.history.len() {
                self.persist(b)?;
            }
        }
        self.received.insert(src, Instant::now());
        self.store.set(&format!("cache-{src}"), &values)?;
        self.ticks.insert(src, values);
        if ui.get_source() as usize == src && self.tick().is_none() {
            self.default_tick(ui);
        }
        Ok(())
    }
    fn process(&mut self, ui: &MainWindow, e: Update) -> Result<()> {
        match e {
            Update::Curve(tag, result) if tag == self.curve_request && ui.get_mode() == 1 => {
                self.remote_samples = result?;
            }
            Update::SpotClasses(result) => match result {
                Ok(catalog) => {
                    self.classes.retain(|k, _| !k.ends_with("-USDT"));
                    self.classes.extend(catalog.classes);
                    self.spot_rules = catalog.cash;
                    self.spot_received = Some(Instant::now());
                    self.spot_at = Instant::now() + Duration::from_secs(1800);
                    self.news_cache.retain(|key, _| !key.starts_with("1:"));
                    if self.selected.starts_with("1:") {
                        self.news_request = self.news_request.wrapping_add(1);
                        self.news_loading = false;
                    }
                    self.store.set("okx-instrument-classes", &self.classes)?;
                }
                Err(_) => self.spot_at = Instant::now() + Duration::from_secs(60),
            },
            Update::Classes(result) => match result {
                Ok(classes) => {
                    self.contract_rules = classes.rules;
                    self.rules_at = Some(Instant::now());
                    self.contract_sizes = self
                        .contract_rules
                        .iter()
                        .map(|(k, rule)| (k.clone(), rule.face))
                        .collect();
                    self.classes.retain(|k, _| !k.ends_with("-USDT-SWAP"));
                    self.classes.extend(classes.classes);
                    self.classes_at = Instant::now() + Duration::from_secs(3600);
                    self.store.set("okx-instrument-classes", &self.classes)?;
                }
                Err(_) => self.classes_at = Instant::now() + Duration::from_secs(60),
            },
            Update::Listed(tag, market, result) => self.receive_listed(ui, tag, market, result)?,
            Update::Shares(result) => self.share_batch(ui, result)?,
            Update::Prices(src, res) => {
                self.loading.remove(&src);
                match res {
                    Ok(list) => self.on_markets(ui, src, list)?,
                    Err(err) if src == ui.get_source() as usize => return Err(err),
                    _ => {}
                }
            }
            Update::Candles(key, p, res) if key == self.selected && p == ui.get_period() => {
                if let Err(error) = &res {
                    if ui.get_trade_tools_open()
                        && matches!(ui.get_trade_tool_detail().as_str(), "精选策略" | "合约分析")
                    {
                        ui.set_tool_message(error.to_string().into());
                    }
                }
                self.bars = res?;
                self.ai.bars_at = Some(Instant::now());
                self.store.set(&format!("bars-{key}-{p}"), &self.bars)?;
                self.offset = self.offset.min(self.bars.len().saturating_sub(self.count));
                self.plot(ui);
                self.refresh_tool_bars(ui);
            }
            Update::Fills(tag, fills) if tag == self.fill_request => {
                self.account.fills = fills;
                self.plot_dirty.set(true);
            }
            Update::Depth(key, res) if key == self.selected => {
                let levels = res?;
                {
                    // Both sides share the same scale so bar widths can be compared.
                    let size = |s: &str| {
                        s.parse::<f32>()
                            .ok()
                            .filter(|n| n.is_finite() && *n > 0.)
                            .unwrap_or_default()
                    };
                    let max = levels
                        .iter()
                        .flat_map(|l| [size(&l.1), size(&l.3)])
                        .fold(f32::MIN_POSITIVE, f32::max);
                    ui.set_bid_sizes(model(levels.iter().map(|l| size(&l.1) / max).collect()));
                    ui.set_ask_sizes(model(levels.iter().map(|l| size(&l.3) / max).collect()));
                }
                ui.set_levels(model(
                    levels
                        .into_iter()
                        .map(|(a, b, c, d)| Row {
                            name: a.into(),
                            meta: b.into(),
                            value: c.into(),
                            detail: d.into(),
                            ..Default::default()
                        })
                        .collect(),
                ));
            }
            Update::Center(tag, result) => self.center_result(ui, tag, result)?,
            Update::Unread(tag, count)
                if tag == self.panel_epoch && ui.get_mode() == 1 && ui.get_panel() != 1 =>
            {
                ui.set_unread(count.min(i32::MAX as u64) as i32)
            }
            Update::Rate(result) => {
                self.fx_pending = false;
                self.fx_failed = result.is_err();
                self.fx_due =
                    Instant::now() + Duration::from_secs(if self.fx_failed { 60 } else { 600 });
                if let Ok(rate) = result {
                    let value = (rate, crate::book::now());
                    self.store.set("usd-cny", &value)?;
                    self.fx = Some(value);
                    if ui.get_source() == ASHARE as i32 {
                        self.plot_dirty.set(true);
                    }
                }
            }
            Update::Logout(result) => {
                self.set_busy(ui, false);
                if result.is_err() {
                    self.note(ui, "本机已退出，服务器注销未确认");
                }
            }
            Update::Login(result) => {
                self.set_busy(ui, false);
                let (session, account) = result?;
                self.clear_share_swap(ui);
                if ui.get_ai_open() {
                    self.ai_leave(ui);
                }
                Self::clear_order(ui);
                self.close_center(ui);
                ui.set_auth_step(0);
                ui.set_account_search("".into());
                ui.set_mode(session.mode);
                self.restore_unit(ui);
                ui.set_scope(session.label().into());
                self.clear_remote_curve();
                self.session = Some(session);
                self.account = account;
                self.refresh_fills();
                self.plot_dirty.set(true);
                self.account_at = Some(Instant::now());
                self.sync_at = Instant::now() + Duration::from_secs(20);
                ui.set_page(3);
                self.funds = Default::default();
                self.funds.pump(
                    ui,
                    self.chain.owners(),
                    self.session.as_ref(),
                    &self.addresses,
                );
                self.note(ui, "已连接账户");
            }
            Update::Account(result, found) => {
                self.set_busy(ui, false);
                for id in found {
                    self.store.finish(&id, "synced")?;
                }
                self.account_at = None;
                let mut account = result?;
                if self.session.as_ref().is_some_and(|s| s.mode >= 2) {
                    account.fills = std::mem::take(&mut self.account.fills);
                }
                self.account = account;
                self.refresh_fills();
                self.plot_dirty.set(true);
                self.account_at = Some(Instant::now());
            }
            Update::Trade(res, id, submitted, automatic) => {
                if ui.get_mode() == 3 && submitted {
                    self.funds.invalidate();
                }
                if automatic {
                    self.ai.pending_order = None;
                    self.ai_render(ui);
                }
                if automatic && res.is_err() {
                    let _ = self.ai_end(ui, "委托未确认，已暂停，请核对订单和保护单");
                }
                self.set_busy(ui, false);
                self.sync_at = Instant::now();
                self.account_at = None;
                if let Err(e) = res {
                    if !id.is_empty() && !submitted {
                        self.store.finish(&id, "not-sent")?;
                    }
                    if !id.is_empty() && submitted {
                        bail!("{e} · 回报待核对，勿重复下单");
                    } else {
                        return Err(e);
                    }
                }
                if !id.is_empty() {
                    self.store.finish(&id, "ack")?;
                }
                self.note(ui, "操作已提交，正在核对账户");
            }
            Update::News(tag, key, result) if tag == self.news_request => {
                self.news_loading = false;
                let (provider, articles) = match result {
                    Ok((provider, articles)) => (provider, Ok(articles)),
                    Err(err) => (String::new(), Err(err.to_string())),
                };
                self.news_cache.insert(
                    key,
                    NewsCache {
                        fetched: Instant::now(),
                        updated: crate::book::now(),
                        provider,
                        articles,
                    },
                );
            }
            _ => {}
        }
        Ok(())
    }
    pub fn pump(&mut self, ui: &MainWindow) -> Result<()> {
        self.refresh_confirmation(ui);
        self.pump_tools(ui);
        self.pump_listed(ui);
        self.chain.pump(ui, &self.store);
        self.addresses.pump(ui, &self.store);
        if std::mem::take(&mut self.chain.settled) {
            self.funds.invalidate();
        }
        let wallets_changed = self.funds.pump(
            ui,
            self.chain.owners(),
            self.session.as_ref(),
            &self.addresses,
        );
        self.render_overview(ui);
        let allow_check = self.prompt.is_none() && !self.personal.updating_blocked();
        let presets_changed = self.updater.pump(ui, &self.store, allow_check);
        self.home.pump(ui, &self.store, &self.updater, self.fx);
        self.personal_pump(ui);
        let time = Instant::now();
        if ui.get_news_open() || ui.get_page() == 1 {
            self.request_news(ui, false);
        }
        let src = ui.get_source() as usize;
        if self.hide_at.is_some_and(|t| time >= t) {
            ui.set_setup_secret("".into());
            ui.set_code("".into());
            self.hide_at = None;
        }
        if self.flash_at.elapsed().as_secs() > 7 {
            ui.set_flash("".into());
        }
        // The instruments endpoint must never delay prices or order processing.
        if (src == 1
            || (ui.get_chain_open() && ui.get_chain_info().venue == 2)
            || (ui.get_page() == 1 && ui.get_trade_filter().assets && self.session.is_some())
            || (ui.get_page() == 2 && self.session.is_some()))
            && time >= self.spot_at
        {
            self.spot_at = time + Duration::from_secs(60);
            let tx = self.feed.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Update::SpotClasses(market::spot_instruments()));
            });
        }
        if src == 0 && time >= self.classes_at {
            self.classes_at = time + Duration::from_secs(60);
            let sender = self.feed.clone();
            std::thread::spawn(move || {
                let _ = sender.send(Update::Classes(market::instruments()));
            });
        }
        if src == ASHARE && ui.get_page() <= 1 {
            self.scan_shares(time);
        }
        let held_shares = self.has_shares();
        if time >= self.refresh_at {
            self.refresh_at = time + Duration::from_secs(12);
            if src != ASHARE || ui.get_page() <= 1 {
                self.fetch(src);
            }
            if held_shares {
                self.fetch(ASHARE);
            }
            for s in 0..ASHARE {
                if self.tools.watching(s)
                    || self
                        .book
                        .positions
                        .iter()
                        .any(|p| p.order.market.starts_with(&format!("{s}:")))
                    || self
                        .book
                        .pending
                        .iter()
                        .any(|o| o.market.starts_with(&format!("{s}:")))
                {
                    self.fetch(s);
                }
            }
        }
        let study_open = ui.get_trade_tools_open()
            && matches!(ui.get_trade_tool_detail().as_str(), "合约分析" | "精选策略");
        if time >= self.details_at && (ui.get_show_chart() || ui.get_ai_open() || study_open) {
            self.fetch_detail(ui);
        }
        if self.session.is_some() && self.prompt.is_none() && time >= self.sync_at {
            self.sync(ui)?;
        }
        if (ui.get_currency() == 2
            || held_shares
            || (src == ASHARE && self.session.is_none() && ui.get_page() <= 1))
            && time >= self.fx_due
            && !self.fx_pending
        {
            self.fx_pending = true;
            let sender = self.feed.clone();
            std::thread::spawn(move || {
                let _ = sender.send(Update::Rate(market::usd_cny()));
            });
        }
        self.update_equity(ui, time)?;
        if time >= self.backup_at && !ui.get_show_archives() && self.prompt.is_none() {
            self.backup_at = time + Duration::from_secs(600);
            self.store.snapshot(false)?;
            ui.set_backup(self.store.backup_note.clone().into());
        }
        let mut dirty = presets_changed || wallets_changed;
        while let Ok(update) = self.updates.try_recv() {
            if let Err(err) = self.process(ui, update) {
                self.note(ui, err);
            }
            dirty = true;
        }
        if !self.busy && self.session.as_ref().is_some_and(Session::expired) {
            self.dismiss_prompt(ui);
            self.disconnect(ui);
            ui.set_history_details("".into());
            ui.set_page(4);
            ui.set_settings_page(crate::SettingsPage::Account);
            self.note(ui, "会话已过期，请重新登录");
            dirty = true;
        }
        let mut quote = None;
        let mut watched = Vec::new();
        let watching = self.tools.watching(src);
        while let Ok((key, price)) = self.rx.try_recv() {
            if src != ASHARE && key == self.selected {
                if watching {
                    watched.push((key, price));
                }
                quote = Some(price);
            }
        }
        if !watched.is_empty() {
            self.check_alerts(
                ui,
                watched.iter().map(|(key, price)| (key.as_str(), *price)),
            );
        }
        if let Some(price) = quote {
            if let Some(t) = self
                .ticks
                .get_mut(&src)
                .and_then(|list| list.iter_mut().find(|t| t.key == self.selected))
            {
                t.price = price;
                self.last_ws = Some(time);
                if self.personal.writer()
                    && (self
                        .book
                        .positions
                        .iter()
                        .any(|p| p.order.market == self.selected)
                        || self.book.pending.iter().any(|o| o.market == self.selected))
                {
                    let mut b = self.book.clone();
                    b.mark(&self.selected, price)?;
                    if b.history.len() != self.book.history.len() {
                        self.persist(b)?;
                    } else {
                        self.book = b;
                        self.plot_dirty.set(true);
                    }
                }
                if let Some(bar) = self.bars.last_mut() {
                    let n = price.to_string().parse::<f64>()?;
                    let length = market::BAR_SECONDS[ui.get_period() as usize];
                    if crate::book::now() >= bar.ts.saturating_add(length) {
                        self.details_at =
                            self.details_at.min(Instant::now() + Duration::from_secs(1));
                    } else {
                        // A later trade cannot rewrite a closed candle used in a backtest.
                        bar.close = n;
                        bar.low = bar.low.min(n);
                        bar.high = bar.high.max(n);
                        if ui.get_show_chart() {
                            self.plot(ui);
                        }
                    }
                }
                dirty = true;
            }
        }
        let mut remote = std::mem::take(&mut self.remote);
        if let Err(e) = remote.pump(self, ui) {
            remote.stop(self, ui, "异常，远程已安全关闭");
            self.note(ui, format!("远程异常 · {e}"));
        }
        self.remote = remote;
        self.ai_pump(ui);
        if dirty {
            self.render(ui);
        } else if ui.get_show_ticket() {
            if src == ASHARE {
                self.render_share_swap(ui);
            }
            self.render_ticket(ui);
        } else if ui.get_page() == 1 && src == ASHARE {
            self.render_share_swap(ui);
        }
        self.status(ui);
        Ok(())
    }
    fn news_render(&self, ui: &MainWindow) {
        ui.set_news_enabled(self.news_enabled);
        ui.set_news_loading(self.news_loading);
        let Some(tick) = self.tick() else {
            ui.set_news_title(ui.get_words().news);
            ui.set_news_status("请先选择交易对".into());
            ui.set_news_rows(model(vec![]));
            return;
        };
        ui.set_news_title(format!("{} · {}", tick.label, ui.get_words().news).into());
        if !self.news_enabled {
            ui.set_news_status("新闻已关闭，可在交易页直接启用".into());
            ui.set_news_rows(model(vec![]));
            return;
        }
        if tick.source == 4 {
            ui.set_news_status("预测市场暂不支持相关新闻".into());
            ui.set_news_rows(model(vec![]));
            return;
        }
        let Some(entry) = self.news_cache.get(&self.selected) else {
            ui.set_news_status(
                if self.news_loading {
                    "正在获取相关新闻…"
                } else {
                    "即将获取相关新闻…"
                }
                .into(),
            );
            ui.set_news_rows(model(vec![]));
            return;
        };
        match &entry.articles {
            Ok(articles) if articles.is_empty() => {
                ui.set_news_status(format!("{} 暂无相关新闻", entry.provider).into());
                ui.set_news_rows(model(vec![]));
            }
            Ok(articles) => {
                let visible = articles
                    .iter()
                    .filter(|a| self.updater.show_news(a))
                    .collect::<Vec<_>>();
                ui.set_news_status(
                    format!(
                        "{} · {} 条 · 更新于 {}",
                        entry.provider,
                        visible.len(),
                        time_label(entry.updated)
                    )
                    .into(),
                );
                ui.set_news_rows(model(
                    visible
                        .into_iter()
                        .map(|a| Row {
                            key: a.link.clone().into(),
                            name: a.title.clone().into(),
                            meta: format!(
                                "{} · {}",
                                a.source,
                                if a.published > 0 {
                                    time_label(a.published)
                                } else {
                                    "时间未知".into()
                                }
                            )
                            .into(),
                            detail: a.summary.clone().into(),
                            ..Default::default()
                        })
                        .collect(),
                ));
            }
            Err(err) => {
                ui.set_news_status(format!("暂时无法获取相关新闻：{err}").into());
                ui.set_news_rows(model(vec![]));
            }
        }
    }
    fn request_news(&mut self, ui: &MainWindow, force: bool) {
        if !self.news_enabled || cfg!(test) {
            return;
        }
        let Some(tick) = self.tick().cloned() else {
            return;
        };
        if tick.source == 4 {
            return;
        }
        if !force
            && self
                .news_cache
                .get(&tick.key)
                .is_some_and(|entry| entry.fetched.elapsed() < NEWS_TTL)
        {
            return;
        }
        if self.news_loading && !force {
            return;
        }
        let stock = tick.source == ASHARE || self.classes.get(tick.symbol()) == Some(&true);
        let tag = self.news_request.wrapping_add(1);
        self.news_request = tag;
        self.news_loading = true;
        ui.set_news_loading(true);
        let key = tick.key.clone();
        let sender = self.feed.clone();
        std::thread::spawn(move || {
            let result = crate::news::fetch(&tick, stock);
            let _ = sender.send(Update::News(tag, key, result));
        });
    }
    fn news_for_ai(
        &mut self,
        tick: &Tick,
    ) -> std::result::Result<Vec<crate::news::Article>, String> {
        if let Some(entry) = self.news_cache.get(&tick.key) {
            if entry.fetched.elapsed() < NEWS_TTL || cfg!(test) {
                return entry.articles.clone();
            }
        }
        if cfg!(test) {
            return Ok(Vec::new());
        }
        let stock = tick.source == ASHARE || self.classes.get(tick.symbol()) == Some(&true);
        let result = crate::news::fetch(tick, stock);
        let entry = match &result {
            Ok((provider, articles)) => NewsCache {
                fetched: Instant::now(),
                updated: crate::book::now(),
                provider: provider.clone(),
                articles: Ok(articles.clone()),
            },
            Err(err) => NewsCache {
                fetched: Instant::now(),
                updated: crate::book::now(),
                provider: String::new(),
                articles: Err(err.to_string()),
            },
        };
        self.news_cache.insert(tick.key.clone(), entry);
        result
            .map(|(_, articles)| articles)
            .map_err(|err| err.to_string())
    }
    fn status(&self, ui: &MainWindow) {
        if ui.get_source() == ASHARE as i32 {
            return self.share_status(ui);
        }
        let is_live = self.tick().is_some_and(|t| self.fresh(t));
        ui.set_connected(is_live);
        let kind = if self.last_ws.is_some_and(|v| v.elapsed().as_secs() < 12) {
            "实时推送"
        } else if is_live {
            "行情快照"
        } else if self.loading.contains(&(ui.get_source() as usize)) {
            "连接中"
        } else {
            "行情过期 · 暂停下单"
        };
        let msg = format!(
            "{}   /   {}   ·   {}",
            SOURCES[ui.get_source() as usize],
            kind,
            chrono::Local::now().format("%H:%M:%S")
        );
        if ui.get_status() != msg {
            ui.set_status(msg.into());
        }
    }
    fn local_account(&self) -> Account {
        let b = &self.book;
        let mut a = Account {
            equity: b.equity(),
            available: b.free(),
            pnl: b.pnl(),
            ..Default::default()
        };
        a.coins.insert(
            "USDT".into(),
            crate::session::CurrencyBalance {
                equity: Some(a.equity),
                cash: Some(b.balance),
                available: Some(a.available),
                frozen: b.used().checked_add(b.frozen()),
                ..Default::default()
            },
        );
        for p in &b.positions {
            let o = &p.order;
            if o.kind == Kind::Swap {
                a.stops.insert(o.id.to_string(), (o.tp, o.sl));
            }
            a.positions.push(Item {
                id: o.id.to_string(),
                market: o.market.clone(),
                attached_stops: o.tp.is_some() || o.sl.is_some(),
                position: Some(crate::session::PositionData {
                    spot: o.kind == Kind::Spot,
                    quantity: o.qty,
                    entry: Some(p.entry),
                    liquidation: p.isolated_liquidation(),
                    mark: Some(p.mark),
                    margin: (o.kind == Kind::Swap).then_some(p.margin),
                    pnl: Some(p.pnl()),
                    ratio: p.pnl().checked_div(p.margin),
                }),
                title: self.name(&o.market),
                caption: if share::is_stock(&o.market) {
                    format!("模拟代币 · {}", o.qty)
                } else {
                    format!(
                        "{} {}× · {}",
                        if o.long { "多" } else { "空" },
                        o.leverage,
                        o.qty
                    )
                },
                detail: format!("均价 {}", fmt(p.entry, 8)),
                value: fmt(p.pnl(), 5),
                gain: p.pnl() >= D::ZERO,
                ..Default::default()
            });
        }
        self.listed_positions(&mut a);
        for o in &b.pending {
            a.orders.push(Item {
                id: o.id.to_string(),
                market: o.market.clone(),
                order_type: if o.limit.is_some() { "limit" } else { "market" }.into(),
                attached_stops: o.tp.is_some() || o.sl.is_some(),
                position: None,
                title: self.name(&o.market),
                caption: format!("{} · {}", if o.long { "买入" } else { "开空" }, o.qty),
                detail: "点击撤单".into(),
                value: fmt(o.limit.unwrap_or_default(), 8),
                gain: o.long,
            });
        }
        for (index, r) in b.history.iter().enumerate().rev().take(100) {
            a.history.push(Item {
                id: format!("{index}:{}", r.id),
                title: self.name(&r.market),
                caption: r.note.clone(),
                value: fmt(r.change, 6),
                detail: format!("{} · 详情", time_label(r.time)),
                gain: r.change >= D::ZERO,
                ..Default::default()
            });
        }
        a
    }
    pub fn render(&self, ui: &MainWindow) {
        if self.plot_dirty.get() {
            self.plot(ui);
        }
        self.render_listed(ui);
        self.render_share_swap(ui);
        if ui.get_page() == 4 && ui.get_mode() == 0 {
            ui.set_paper_total(fmt(self.book.total_balance(), 8).into());
            ui.set_paper_minimum(
                self.book
                    .minimum_balance()
                    .round_dp_with_strategy(8, rust_decimal::RoundingStrategy::ToPositiveInfinity)
                    .normalize()
                    .to_string()
                    .into(),
            );
        }
        self.status(ui);
        self.news_render(ui);
        let page = ui.get_page();
        let src = ui.get_source() as usize;
        let local;
        let a = if self.session.is_some() {
            &self.account
        } else {
            local = self.local_account();
            &local
        };
        let (unit, rate, hint) = match ui.get_currency() {
            1 => ("USD", D::ONE, "1 USDT ≈ 1 USD".to_owned()),
            2 => match self.fx {
                Some((rate, ts)) => {
                    let tag = if self.fx_failed || crate::book::now() - ts > 600 {
                        "缓存汇率"
                    } else {
                        "参考汇率"
                    };
                    (
                        "CNY",
                        rate,
                        format!("{tag}  1 USD ≈ {} CNY · {}", fmt(rate, 5), time_label(ts)),
                    )
                }
                None => (
                    "USDT",
                    D::ONE,
                    if self.fx_failed {
                        "汇率不可用，显示 USDT"
                    } else {
                        "更新汇率中，显示 USDT"
                    }
                    .to_owned(),
                ),
            },
            _ => ("USDT", D::ONE, String::new()),
        };
        let display = |v: D| {
            v.checked_mul(rate)
                .map(|v| fmt(v, 4))
                .unwrap_or_else(|| "—".into())
                .into()
        };
        ui.set_unit(unit.into());
        ui.set_rate_hint(hint.into());
        ui.set_equity(display(a.equity));
        if page == 0 {
            self.home.render(ui, &self.updater, self.fx);
        }
        self.render_overview(ui);
        ui.set_card_free(display(a.available));
        ui.set_available(fmt(a.available, 4).into());
        if ui.get_show_ticket() {
            self.render_ticket(ui);
            self.render_activity(ui, a);
        }
        ui.set_pnl(display(a.pnl));
        ui.set_profit(a.pnl >= D::ZERO);
        if matches!(page, 0 | 3) || ui.get_valuation_open() {
            if ui.get_mode() < 2 {
                let samples = if ui.get_mode() == 1 {
                    &self.remote_samples
                } else {
                    &self.book.equity_samples
                };
                chart::draw_equity(ui, samples, a.equity, crate::book::now());
            } else {
                ui.set_curve(Default::default());
                ui.set_curve_info("当前账户暂无估值历史".into());
                ui.set_curve_start("".into());
                ui.set_curve_end("".into());
            }
        }
        ui.set_extra(if self.session.is_some() {
            if ui.get_mode() == 1 {
                "服务器模拟账户快照"
            } else {
                "OKX 账户快照 · 合约按张，现货按数量"
            }
            .into()
        } else {
            format!(
                "占用 {}    冻结 {}    手续费 {}",
                fmt(self.book.used(), 3),
                fmt(self.book.frozen(), 3),
                fmt(self.book.fees, 4)
            )
            .into()
        });
        if page == 0 {
            let view = self.views[src];
            ui.set_market_group(view.group);
            ui.set_sort_key(view.sort);
            ui.set_ascending(view.ascending);
            ui.set_no_classes(
                src <= 1
                    && view.group >= 2
                    && !self
                        .classes
                        .keys()
                        .any(|s| s.ends_with(if src == 1 { "-USDT" } else { "-USDT-SWAP" })),
            );
            let mut rows = view.rows(
                self.ticks.get(&src).map(Vec::as_slice).unwrap_or_default(),
                &self.classes,
                &self.stars,
                ui.get_only_stars(),
                &ui.get_search(),
                &self.updater.content,
            );
            if src < 4 {
                self.updater.filter(&mut rows);
            }
            ui.set_selection_visible(rows.iter().any(|t| t.key == self.selected));
            let rows = rows
                .into_iter()
                .map(|t| Row {
                    key: t.key.clone().into(),
                    name: t.label.clone().into(),
                    code: if src == ASHARE {
                        t.symbol().to_ascii_uppercase().into()
                    } else {
                        SharedString::default()
                    },
                    meta: if src == ASHARE {
                        share_turnover(t.volume)
                    } else {
                        view.metric(t).map(turnover).unwrap_or_else(|| "—".into())
                    }
                    .into(),
                    value: if src == ASHARE {
                        format!("{:.2}", t.price)
                    } else {
                        fmt(t.price, 8)
                    }
                    .into(),
                    detail: if src == 4 {
                        format!("{}%", fmt(t.price * D::from(100), 2))
                    } else {
                        format!("{:+.2}%", t.change)
                    }
                    .into(),
                    up: t.change >= 0.,
                    flag: self.stars.contains(&t.key),
                })
                .collect();
            ui.set_rows(model(rows));
        } else if page == 2 || page == 3 || (page == 1 && ui.get_desktop()) {
            let data = if page == 3 || ui.get_tab() == 2 {
                &a.history
            } else if ui.get_tab() == 1 {
                &a.orders
            } else {
                &a.positions
            };
            let mut holdings = Vec::new();
            if page != 3 && ui.get_tab() == 0 && a.spot_loaded {
                for (base, qty) in &a.cash {
                    let symbol = format!("{base}-USDT");
                    if *qty > D::ZERO
                        && (self.classes.get(&symbol) == Some(&true)
                            || (ui.get_mode() >= 2 && self.spot_rules.contains_key(&symbol)))
                    {
                        holdings.push(Item {
                            id: format!("spot:{symbol}"),
                            caption: if self.classes.get(&symbol) == Some(&true) {
                                "代币化股票 · 现货"
                            } else {
                                "OKX 现货"
                            }
                            .into(),
                            title: symbol,
                            detail: "可卖 · 去交易".into(),
                            value: qty.to_string(),
                            gain: true,
                            ..Default::default()
                        });
                    }
                }
                holdings.sort_by(|a, b| a.title.cmp(&b.title));
            }
            let q = ui.get_account_search().trim().to_lowercase();
            ui.set_rows(model(
                data.iter()
                    .chain(&holdings)
                    .filter(|r| {
                        page == 3
                            || ui.get_tab() != 1
                            || ui.get_mode() < 2
                            || !r.title.ends_with("-USDT")
                            || self.spot_rules.contains_key(&r.title)
                    })
                    .filter(|r| {
                        page != 2
                            || q.is_empty()
                            || [&r.title, &r.caption, &r.detail, &r.id]
                                .iter()
                                .any(|field| field.to_lowercase().contains(&q))
                    })
                    .map(row)
                    .collect(),
            ));
        }
        if page == 1 || page == 0 || ui.get_ai_open() {
            ui.set_selected(self.selected.clone().into());
            let t = self.tick();
            ui.set_stock_spot(
                t.is_some_and(|t| t.source == 1 && self.classes.get(t.symbol()) == Some(&true)),
            );
            ui.set_star(self.stars.contains(&self.selected));
            ui.set_symbol(match t {
                Some(t) if src == ASHARE => {
                    format!("{} {}", t.label, t.symbol().to_ascii_uppercase()).into()
                }
                Some(t) => t.label.clone().into(),
                None if src == ASHARE => "选择股票或指数".into(),
                None => "选择交易对".into(),
            });
            ui.set_price(
                t.map(|t| {
                    if src == ASHARE {
                        format!("{:.2}", t.price)
                    } else {
                        fmt(t.price, 8)
                    }
                })
                .unwrap_or_else(|| "—".into())
                .into(),
            );
            ui.set_rising(t.is_some_and(|t| t.change >= 0.));
            ui.set_change(
                t.map(|t| {
                    if t.source == 4 {
                        t.label.clone()
                    } else if t.source == ASHARE {
                        format!(
                            "涨跌 {:+.2}%   成交额 {}",
                            t.change,
                            share_turnover(t.volume)
                        )
                    } else {
                        format!(
                            "24H  {:+.2}%     成交额  {}     ·    拖动查看历史",
                            t.change,
                            turnover(t.volume)
                        )
                    }
                })
                .unwrap_or_default()
                .into(),
            );
        }
    }
}

impl Desk {
    fn select(&mut self, ui: &MainWindow, key: &str) -> Result<()> {
        if ui.get_page() == 0 {
            ensure!(
                self.find(key)
                    .is_some_and(|t| t.source == ui.get_source() as usize),
                "行情列表已变化，请重新选择"
            );
            self.choose(ui, key.into());
            if !ui.get_wide() {
                ui.set_page(1);
            }
            return Ok(());
        }
        if ui.get_page() == 3
            || ui.get_tab() == 2 && (ui.get_page() == 2 || ui.get_page() == 1 && ui.get_desktop())
        {
            ui.set_history_details(self.history_detail(key)?.into());
            return Ok(());
        }
        if !(ui.get_page() == 2 || (ui.get_desktop() && ui.get_page() == 1)) {
            return Ok(());
        }
        if let Some(symbol) = key.strip_prefix("spot:") {
            ensure!(
                ui.get_tab() == 0
                    && self.account.spot_loaded
                    && (self.classes.get(symbol) == Some(&true)
                        || (ui.get_mode() >= 2 && self.spot_rules.contains_key(symbol))),
                "请刷新现货持仓"
            );
            self.open_spot_ticket(ui, symbol);
            return Ok(());
        }
        self.manage(ui, key, ui.get_tab() == 0)
    }
    fn open_spot_ticket(&mut self, ui: &MainWindow, symbol: &str) {
        ui.set_source(1);
        ui.set_search("".into());
        self.choose(ui, format!("1:{symbol}"));
        ui.set_sell_spot(true);
        ui.set_limit_order(false);
        ui.set_page(1);
        self.refresh_at = Instant::now();
    }
    fn manage(&mut self, ui: &MainWindow, key: &str, close: bool) -> Result<()> {
        if self.session.is_none() {
            self.personal.can_write()?;
        }
        ensure!(
            self.session.as_ref().is_none_or(Session::can_trade),
            "账户为只读，无法操作"
        );
        let local;
        let a = if self.session.is_some() {
            &self.account
        } else {
            local = self.local_account();
            &local
        };
        let list = if close { &a.positions } else { &a.orders };
        let item = list.iter().find(|i| i.id == key).context("记录已更新")?;
        if !close && ui.get_mode() >= 2 && item.title.ends_with("-USDT") {
            ensure!(
                self.spot_rules.contains_key(&item.title),
                "请刷新现货交易规则"
            );
        }
        if close {
            if self.session.is_none() && crate::derivatives::valid_record(&item.market) {
                return self
                    .manage_listed(ui, key.strip_prefix("D:").context("持仓已变化")?.parse()?);
            }
            if share::is_stock(&item.market) {
                let market = item.market.clone();
                return self.open_share_sale(ui, &market);
            }
            return self.open_position(ui, item.clone(), a.stops.contains_key(key));
        }
        let account = self.identity()?;
        ui.set_details(
            format!(
                "{} · {}\n{}    {}\n此操作无法撤回",
                ui.get_scope(),
                item.title,
                item.caption,
                item.detail,
            )
            .into(),
        );
        ui.set_dialog("撤销委托".into());
        ui.set_confirm_label("确认撤单".into());
        self.prompt = Some(Prompt::Cancel {
            id: key.into(),
            account,
        });
        self.start_confirmation(ui, 30, true);
        Ok(())
    }
    fn execute(&mut self, ui: &MainWindow, op: Operation) -> Result<()> {
        self.execute_inner(ui, op, None)
    }
    fn execute_inner(
        &mut self,
        ui: &MainWindow,
        op: Operation,
        protection: Option<crate::session::Protection>,
    ) -> Result<()> {
        op.check_market()?;
        if let Operation::Spot { ref order, .. } = op {
            ensure!(
                self.session.is_some()
                    && protection.is_none()
                    && order.market == self.selected
                    && self.current(&order.market)?.source == 1,
                "请重新确认现货委托"
            );
        }
        if let Operation::Open(ref o) = op {
            if o.kind == Kind::Swap {
                self.ensure_open_allowed()?;
            }
            ensure!(
                !o.high_leverage || (ui.get_mode() < 2 && ui.get_high_leverage()),
                "直连不支持危险⚠️杠杠"
            );
            self.current(&o.market)?;
        }
        if let Some(session) = self.session.clone() {
            ensure!(
                self.account_at.is_some_and(|t| t.elapsed().as_secs() < 60),
                "请先刷新并确认账户状态"
            );
            let mut id = String::new();
            if session.mode >= 2 {
                let symbol = match &op {
                    Operation::Open(o) => Some(o.market.trim_start_matches("0:")),
                    Operation::Spot { order, .. } => order.market.strip_prefix("1:"),
                    Operation::Close(key, _) => key.split('|').next(),
                    _ => None,
                };
                if let Some(sym) = symbol {
                    id = format!(
                        "n{}{}",
                        chrono::Utc::now().timestamp_micros(),
                        std::process::id()
                    );
                    self.store.reserve(&id, sym)?;
                }
            }
            self.set_busy(ui, true);
            let sender = self.feed.clone();
            if let Some(g) = &protection {
                self.ai.pending_order = Some(g.cancelled.clone());
            }
            std::thread::spawn(move || {
                let mut submitted = false;
                let result = session.execute_inner(&op, &id, &mut submitted, protection.as_ref());
                let _ = sender.send(Update::Trade(result, id, submitted, protection.is_some()));
            });
        } else {
            self.personal.can_write()?;
            let mut b = self.book.clone();
            match op {
                Operation::Open(o) => {
                    let price = self.paper_price(&o.market)?;
                    b.place(o, price)?;
                }
                Operation::Stops(id, tp, sl) => {
                    let pos = b
                        .positions
                        .iter()
                        .find(|p| p.order.id.to_string() == id)
                        .context("持仓已关闭")?;
                    b.change_stops(id.parse()?, self.paper_price(&pos.order.market)?, tp, sl)?;
                }
                Operation::Cancel(id) => b.cancel(id.parse()?)?,
                Operation::Margin(id, amount) => b.add_margin(id.parse()?, amount)?,
                Operation::Close(id, qty) => {
                    let key = &b
                        .positions
                        .iter()
                        .find(|p| p.order.id.to_string() == id)
                        .context("持仓已关闭")?
                        .order
                        .market;
                    b.close(id.parse()?, qty, self.paper_price(key)?, "平仓")?;
                }
                Operation::Spot { .. } => bail!("当前账户已切换"),
                Operation::Sync => return Ok(()),
            }
            self.persist(b)?;
            self.note(ui, "模拟操作完成");
        }
        ui.set_quantity("".into());
        Ok(())
    }
    fn open_exchange(&mut self, ui: &MainWindow) -> Result<()> {
        let Some(pair) = self.chain.pair() else {
            self.chain.warn(ui, "该代币暂无对应的 OKX 现货");
            return Ok(());
        };
        let Some(session) = self
            .session
            .as_ref()
            .filter(|s| s.mode == ui.get_mode() && matches!(s.mode, 2 | 3))
        else {
            self.chain.close(ui);
            ui.set_page(4);
            ui.set_settings_page(crate::SettingsPage::Account);
            self.note(ui, "请先连接 OKX 模拟盘或实盘，再选择现货交易对");
            self.render(ui);
            return Ok(());
        };
        if !session.can_trade() {
            self.chain.warn(ui, "当前账户无交易权限");
            return Ok(());
        }
        let key = format!("1:{pair}");
        if !self.spot_rules.contains_key(&pair)
            || self
                .spot_received
                .is_none_or(|t| t.elapsed().as_secs() > 90)
            || self.find(&key).is_none()
        {
            self.chain.warn(ui, "交易对不可用或行情未就绪，请稍后重试");
            if !cfg!(test) {
                self.spot_at = Instant::now();
                self.fetch(1);
            }
            return Ok(());
        }
        self.chain.close(ui);
        ui.set_source(1);
        ui.set_search("".into());
        self.choose(ui, key);
        ui.set_page(1);
        ui.set_limit_order(false);
        self.refresh_at = Instant::now();
        self.sync_at = Instant::now();
        self.render(ui);
        Ok(())
    }

    pub fn suspend_ui(&mut self, ui: &MainWindow) {
        self.close_listed(ui);
        self.listed.disconnect();
        self.clear_share_swap(ui);
        Self::clear_capital(ui);
        ui.invoke_clear_private_fields();
        if self.prompt.is_some() {
            self.dismiss_prompt(ui);
        }
        self.hide_at = None;
        // Discard a late TOTP setup reply if the user left the security screen.
        if ui.get_panel() == 4 {
            self.panel_epoch = self.panel_epoch.wrapping_add(1);
        }
        ui.set_setup_secret("".into());
        if ui.get_login_mode() != 1 {
            ui.set_login("".into());
        }
        if ui.get_wallet_flow() > 0 {
            self.addresses.lock_wallet(ui);
        }
        if ui.get_wallet_page() > 1 {
            self.chain.wallet_action(ui, "back");
        }
    }
    pub fn action(&mut self, ui: &MainWindow, action: &str, arg: &str) -> Result<()> {
        if action == "suspend" {
            self.suspend_ui(ui);
            return Ok(());
        }
        if ui.get_listed_open()
            && !action.starts_with("listed-")
            && !matches!(action, "confirm" | "dismiss" | "rc-cut")
        {
            return Ok(());
        }
        if !ui.get_history_details().is_empty() && action != "rc-cut" {
            if action == "dismiss" {
                ui.set_history_details("".into());
            }
            return Ok(());
        }
        if ui.get_source() == ASHARE as i32 {
            if action == "estimate" && !self.share_contract(ui) {
                self.render_share_swap(ui);
                return Ok(());
            }
            if matches!(action, "market-preset" | "spot-side" | "activity-spot")
                || action.starts_with("tool-")
                || (!self.share_contract(ui)
                    && matches!(
                        action,
                        "order"
                            | "pick"
                            | "size"
                            | "order-unit"
                            | "ticket-close"
                            | "activity-manage"
                            | "activity-cancel"
                            | "leverage"
                    ))
            {
                bail!(market::READ_ONLY)
            }
        }
        if action == "estimate" {
            if ui.get_page() == 1 {
                self.render_ticket(ui);
            }
            return Ok(());
        }
        if ui.get_watch_page() != 0
            && !action.starts_with("watch-")
            && !matches!(action, "rc-cut" | "confirm" | "dismiss")
        {
            return Ok(());
        }
        if ui.get_wallet_page() != 0
            && !action.starts_with("wallet-")
            && !matches!(action, "rc-cut" | "dismiss" | "confirm")
        {
            return Ok(());
        }
        if ui.get_chain_open()
            && !action.starts_with("wallet-")
            && !action.starts_with("chain-")
            && !matches!(action, "rc-cut" | "dismiss" | "confirm")
        {
            return Ok(());
        }
        if self.prompt.is_some()
            && !matches!(
                action,
                "dismiss"
                    | "confirm"
                    | "edit-stops"
                    | "position-margin"
                    | "position-close"
                    | "position-all"
                    | "position-revise"
                    | "rc-cut"
            )
        {
            bail!("请先完成或取消确认")
        }
        if action == "personal" {
            return self.personal_action(ui, arg);
        }
        if ui.get_personal_open() && !matches!(action, "filter" | "rc-cut") {
            bail!("请先关闭本地账号页面")
        }
        if self.personal.active() && matches!(action, "snapshots" | "reset" | "restore") {
            bail!(personal::LOCKED)
        }
        if action == "rc-cut" && ui.get_wallet_flow() > 0 {
            self.addresses.lock_wallet(ui);
        }
        if action.starts_with("rc-") {
            ensure!(
                ui.get_rc_open() || matches!(action, "rc-open" | "rc-cut"),
                "请先打开远程控制"
            );
            let mut remote = std::mem::take(&mut self.remote);
            let result = remote.action(self, ui, action, arg);
            self.remote = remote;
            if action == "rc-cut" && self.personal.active() {
                self.personal.stop(&self.store)?;
                self.personal_render(ui);
            }
            return result;
        }
        if ui.get_rc_open() {
            bail!("请先返回主界面")
        }
        if matches!(action, "confirm" | "edit-stops") || action.starts_with("position-") {
            ensure!(self.refresh_confirmation(ui), "确认超时，请重新核对订单");
            ensure!(!self.busy, "正在同步账户，请稍候");
            ensure!(ui.get_pad_target().is_empty(), "请先完成输入");
            if action == "confirm" {
                ensure!(Instant::now() >= self.confirm_after, "请先核对操作");
            }
            if action.starts_with("position-")
                || (action == "confirm"
                    && matches!(&self.prompt, Some(Prompt::Position(draft)) if draft.editing()))
            {
                return self.position_action(ui, action);
            }
        }
        if let Some(op) = action.strip_prefix("listed-") {
            return self.listed_action(ui, op, arg);
        }
        if let Some(op) = action.strip_prefix("watch-") {
            ensure!(
                (ui.get_funds_open() && matches!(ui.get_page(), 0 | 3)) || ui.get_page() == 4,
                "请打开资金页"
            );
            if op == "open" && ui.get_page() == 4 {
                self.close_center(ui);
            }
            self.addresses.action(ui, &self.store, op, arg);
            self.funds.pump(
                ui,
                self.chain.owners(),
                self.session.as_ref(),
                &self.addresses,
            );
            return Ok(());
        }
        if let Some(op) = action.strip_prefix("wallet-") {
            self.chain.wallet_action(ui, op);
            self.funds.pump(
                ui,
                self.chain.owners(),
                self.session.as_ref(),
                &self.addresses,
            );
            return Ok(());
        }
        if let Some(op) = action.strip_prefix("funds-") {
            ensure!(matches!(ui.get_page(), 0 | 3 | 4), "请打开资金页");
            match op {
                "open" => {
                    ui.set_funds_open(true);
                    ui.set_funds_message("".into());
                }
                "refresh" => self.funds.refresh(),
                "back" => {
                    if ui.get_chain_info().waiting {
                        self.chain.wallet_action(ui, "external");
                    }
                    ui.set_funds_open(false);
                }
                _ => bail!("请打开资金页"),
            }
            self.funds.pump(
                ui,
                self.chain.owners(),
                self.session.as_ref(),
                &self.addresses,
            );
            return Ok(());
        }
        if let Some(op) = action.strip_prefix("chain-") {
            if op == "exchange" && ui.get_chain_open() {
                return self.open_exchange(ui);
            }
            self.chain.action(ui, op, arg);
            if op == "venue" && self.chain.pair().is_some() && !cfg!(test) {
                self.fetch(1);
                self.spot_at = Instant::now();
            }
            return Ok(());
        }
        if action.starts_with("ai-") {
            let provider = ui.get_ai_provider();
            self.ai_action(ui, action, arg)?;
            if provider != ui.get_ai_provider() {
                self.updater.model_labels(ui);
            }
            self.render(ui);
            return Ok(());
        }
        if ui.get_ai_open()
            && !action.starts_with("news-")
            && !matches!(action, "dismiss" | "confirm" | "filter")
        {
            bail!("请先退出 AI 分析")
        }
        if matches!(action, "home-notice" | "home-refresh") {
            ensure!(
                ui.get_page() == 0 && ui.get_bulletins_open(),
                "请先打开公告"
            );
            if action == "home-refresh" {
                self.home.refresh();
                return Ok(());
            }
            return self.home.visit(arg);
        }
        if let Some(op) = action.strip_prefix("tool-") {
            if let Err(error) = self.tool_action(ui, op, arg) {
                ui.set_tool_message(error.to_string().into());
            }
            return Ok(());
        }
        if action.starts_with("update-") {
            return self.update_action(ui, action);
        }
        if self.busy
            && matches!(
                action,
                "connect"
                    | "guest"
                    | "submit-form"
                    | "test-host"
                    | "clear-host"
                    | "auth-step"
                    | "profile"
                    | "inbox"
                    | "ledger"
                    | "events"
                    | "read"
                    | "read-all"
                    | "setup"
                    | "enable"
                    | "disable"
                    | "resend"
                    | "server-reset"
                    | "local"
                    | "order"
                    | "login-mode"
                    | "restore"
                    | "reset"
                    | "paper-adjust"
                    | "select"
                    | "ticket-close"
                    | "activity-manage"
                    | "activity-cancel"
                    | "activity-spot"
            )
        {
            bail!("正在同步账户，请稍候")
        }
        match action {
            "layer" | "param-up" | "param-down" | "defaults" | "chart-preset" => {
                let mut next = self.indicators.clone();
                match action {
                    "defaults" => next = Indicators::default(),
                    "chart-preset" => next = self.updater.choose_chart(arg)?,
                    "layer" => {
                        let item = next
                            .enabled
                            .get_mut(arg.parse::<usize>()?)
                            .context("未知操作")?;
                        *item = !*item;
                    }
                    _ => {
                        let i = arg.parse::<usize>()?;
                        ensure!(i < next.params.len(), "未知操作");
                        next.change(i, action == "param-up");
                    }
                }
                if !self.personal.active() {
                    self.store.set("chart-indicators", &next)?;
                }
                self.indicators = next;
                self.show_indicators(ui);
                self.plot(ui);
            }
            action if action.starts_with("share-") => {
                let result = self.share_action(ui, &action[6..], arg);
                self.render_share_swap(ui);
                return result;
            }
            "pick" => self.choose_price(ui, arg.parse()?)?,
            "size" => {
                self.size_order(ui, arg.parse()?)?;
                self.render_ticket(ui);
                return Ok(());
            }
            "order-unit" => self.switch_unit(ui, arg.parse()?)?,
            "ticket-close" => self.manage_current(ui)?,
            "activity-manage" | "activity-cancel" | "activity-spot" => {
                self.activity_action(ui, action, arg)?;
            }
            "spot-side" => {
                ensure!(matches!(ui.get_source(), 1 | 3), "请选择现货");
                ui.set_sell_spot(arg == "sell");
                if ui.get_sell_spot() && ui.get_mode() < 2 {
                    ui.set_limit_order(false);
                }
                ui.set_quantity("".into());
            }
            "show-test" | "home-all" => {
                ensure!(ui.get_page() == 4, "请先打开设置");
                if action == "show-test" {
                    let value = !ui.get_show_test();
                    self.store.set("show-test-balances", &value)?;
                    ui.set_show_test(value);
                    self.clear_funds(ui);
                } else {
                    let value = !ui.get_home_all();
                    self.store.set("home-all-assets", &value)?;
                    ui.set_home_all(value);
                }
            }
            "currency" => {
                let index = arg.parse::<i32>()?;
                ensure!((0..=2).contains(&index), "未知操作");
                if !self.personal.active() {
                    self.store.set("quote", &index)?;
                }
                ui.set_currency(index);
                if index == 2 && self.fx_failed {
                    self.fx_due = Instant::now();
                }
            }
            "language" => {
                let lang: i32 = arg.parse()?;
                ensure!((0..=3).contains(&lang), "未知语言");
                if !self.personal.active() {
                    self.store.set("language", &lang)?;
                }
                ui.set_language(lang);
                self.updater.labels(ui);
            }
            "leverage" => {
                ensure!(
                    ui.get_mode() < 2
                        && (matches!(ui.get_source(), 0 | 2) || self.share_contract(ui)),
                    "直连不支持危险⚠️杠杠"
                );
                if ui.get_high_leverage() {
                    ui.set_high_leverage(false);
                    ui.set_gear("5".into());
                } else {
                    ui.set_risk(true);
                    ui.set_dialog("开启危险⚠️杠杠".into());
                    ui.set_details(
                        "仅限模拟盘。100 / 500 / 1000 / 2000× 下可能瞬间损失全部保证金。".into(),
                    );
                    self.prompt = Some(Prompt::EnableHigh);
                    self.guard_confirmation(ui);
                }
            }
            "dismiss" => {
                self.dismiss_prompt(ui);
                ui.set_show_archives(false);
                ui.set_news_open(false);
                ui.set_flash("".into());
            }
            "page" => {
                if ui.get_page() == 1 && arg != "1" {
                    self.clear_share_swap(ui);
                }
                if ui.get_page() == 4 {
                    self.close_center(ui);
                }
                ui.set_settings_page(crate::SettingsPage::Overview);
                ui.set_page(arg.parse()?);
                if matches!(ui.get_page(), 0 | 3) {
                    self.funds.pump(
                        ui,
                        self.chain.owners(),
                        self.session.as_ref(),
                        &self.addresses,
                    );
                }
                ui.set_news_open(false);
                if ui.get_page() == 1 {
                    self.details_at = Instant::now();
                }
                if ui.get_page() >= 1 {
                    self.sync_at = Instant::now();
                }
            }
            "news-open" => {
                ui.set_valuation_open(false);
                ui.set_news_open(true);
                self.request_news(ui, false);
            }
            "news-topic" => self.updater.news_filter(ui, arg)?,
            "news-close" => {
                self.updater.news_filter(ui, "")?;
                ui.set_news_open(false);
            }
            "news-refresh" => self.request_news(ui, true),
            "news-toggle" => {
                self.news_enabled = !self.news_enabled;
                self.store.set("news-enabled", &self.news_enabled)?;
                ui.set_news_enabled(self.news_enabled);
                if self.news_enabled {
                    self.request_news(ui, false);
                } else {
                    self.news_cache.clear();
                    self.news_loading = false;
                    self.news_request = self.news_request.wrapping_add(1);
                    ui.set_news_loading(false);
                }
            }
            "news-link" => {
                let link = self
                    .news_cache
                    .get(&self.selected)
                    .and_then(|entry| entry.articles.as_ref().ok())
                    .and_then(|articles| articles.iter().find(|article| article.link == arg))
                    .map(|article| article.link.clone())
                    .context("新闻链接已过期，请刷新新闻")?;
                crate::news::open_link(&link)?;
            }
            "valuation" => {
                ui.set_news_open(false);
                ui.set_valuation_open(arg == "open");
                self.curve_at = Instant::now();
                self.sync_at = Instant::now();
            }
            "curve" => {
                let index = arg.parse::<i32>()?;
                ensure!((0..5).contains(&index), "权益历史无效");
                if ui.get_curve_range() != index {
                    ui.set_curve_range(index);
                    self.clear_remote_curve();
                }
            }
            "tab" => ui.set_tab(arg.parse()?),
            "source" => {
                let src = arg.parse::<usize>()?;
                ensure!(src < SOURCES.len(), "未知市场");
                ui.set_source(src as i32);
                ui.set_search("".into());
                ui.set_flash("".into());
                ui.set_only_stars(false);
                ui.set_news_open(false);
                ui.set_limit_order(false);
                self.default_tick(ui);
                self.refresh_at = Instant::now();
            }
            "filter" => {}
            "market-preset" => {
                ensure!(
                    ui.get_source() < 4 && ui.get_page() == 0,
                    "无效的行情筛选条件"
                );
                self.updater.select(ui, arg.parse()?)?;
            }
            "group" | "sort" | "direction" => {
                let src = ui.get_source() as usize;
                let mut views = self.views;
                let view = &mut views[src];
                match action {
                    "group" => view.group = arg.parse()?,
                    "direction" => view.ascending = !view.ascending,
                    _ => {
                        let key = arg.parse()?;
                        view.ascending = key == view.sort && !view.ascending;
                        view.sort = key;
                    }
                }
                ensure!(view.valid(src), "无效的行情筛选条件");
                if action != "group" && src != ASHARE {
                    self.updater.select(ui, -1)?;
                }
                self.store.set("market-views", &views)?;
                self.views = views;
            }
            "star" => {
                let key = if arg.is_empty() {
                    self.selected.as_str()
                } else {
                    arg
                };
                ensure!(!key.is_empty(), "请先选择交易对");
                if !self.stars.remove(key) {
                    self.stars.insert(key.into());
                }
                if !self.personal.active() {
                    self.store.set("stars", &self.stars)?;
                }
            }
            "period" => {
                let period = arg.parse::<usize>()?;
                ensure!(period < BARS.len(), "无效的 K 线周期");
                ui.set_period(period as i32);
                self.ai.bars_at = None;
                self.bars = self
                    .store
                    .get(&format!("bars-{}-{}", self.selected, ui.get_period()))?
                    .unwrap_or_default();
                self.offset = 0;
                self.plot(ui);
                self.details_at = Instant::now();
            }
            "refresh" => {
                if ui.get_page() == 0 {
                    self.home.refresh();
                }
                if ui.get_page() == 3 || ui.get_page() == 1 && ui.get_trade_filter().assets {
                    self.funds.refresh();
                }
                self.curve_at = Instant::now();
                self.refresh_at = Instant::now();
                self.details_at = Instant::now();
                self.sync_at = Instant::now();
            }
            "accent" => self.updater.change_accent(ui, &self.store, arg)?,
            "theme" => {
                ui.set_light(!ui.get_light());
                if !self.personal.active() {
                    self.store.set("light", &ui.get_light())?;
                }
                self.plot(ui);
            }
            "backup" => {
                self.store.snapshot(true)?;
                ui.set_backup(self.store.backup_note.clone().into());
                self.note(ui, "本地快照已校验");
            }
            "snapshots" => {
                ensure!(self.session.is_none(), "请先回到本地模拟");
                let files = self.store.snapshots()?;
                ensure!(!files.is_empty(), "尚无快照，请先备份");
                let list = files
                    .iter()
                    .enumerate()
                    .map(|(i, path)| {
                        let n = path.file_name().unwrap().to_string_lossy();
                        let label =
                            chrono::NaiveDateTime::parse_from_str(&n[7..21], "%Y%m%d%H%M%S")
                                .map(|t| time_label(t.and_utc().timestamp()))
                                .unwrap_or_else(|_| n.into_owned());
                        SharedString::from(format!("快照 {:02}    {}", i + 1, label))
                    })
                    .collect();
                self.archives = files;
                ui.set_archives(model(list));
                ui.set_show_archives(true);
            }
            "restore" => {
                ensure!(self.session.is_none(), "请先回到本地模拟");
                let file = self
                    .archives
                    .get(arg.parse::<usize>()?)
                    .context("快照已失效")?
                    .clone();
                let b = self.store.preview(&file)?;
                ui.set_show_archives(false);
                ui.set_dialog("恢复本地模拟账本".into());
                ui.set_details(format!("余额 {} USDT · 持仓 {} · 挂单 {}\n恢复前会备份当前账本。仅替换模拟盘，持仓及挂单收到新行情后将重新撮合。", fmt(b.balance, 6), b.positions.len()+b.listed.len(), b.pending.len()).into());
                self.prompt = Some(Prompt::Restore(file));
                self.guard_confirmation(ui);
            }
            "paper-adjust" => self.review_capital(ui)?,
            "reset" => {
                ensure!(self.session.is_none(), "请先回到本地模拟");
                self.prompt = Some(Prompt::Reset);
                self.guard_confirmation(ui);
                ui.set_dialog("重置本地模拟盘".into());
                ui.set_details(
                    format!(
                        "将先保存快照，然后清除当前模拟仓位、委托和流水。\n重置后余额    {} USDT",
                        self.book.reset_book().balance
                    )
                    .into(),
                );
            }
            "select" => self.select(ui, arg)?,
            "order" => self.prepare(ui, arg == "long")?,
            "login-mode" | "local" => {
                Self::clear_form(ui);
                ui.set_auth_step(0);
                if action == "local" {
                    if self.session.as_ref().is_some_and(|s| s.mode == 1) {
                        self.prompt = Some(Prompt::Logout);
                        ui.set_dialog("退出服务器账户".into());
                        ui.set_details(
                            "服务器将注销此账户在所有设备上的会话，当前设备将回到本地模拟。".into(),
                        );
                    } else {
                        self.disconnect(ui);
                        self.note(ui, "本地模拟盘已启用");
                    }
                } else {
                    ensure!(self.session.is_none(), "请先退出当前会话");
                    let mode = arg.parse()?;
                    ensure!((1..=3).contains(&mode), "未知操作");
                    ui.set_login_mode(mode);
                }
            }
            "close-center" => self.close_center(ui),
            "auth-step" | "clear-host" => {
                ensure!(
                    self.session.is_none() && ui.get_login_mode() == 1,
                    "未知操作"
                );
                Self::clear_form(ui);
                if action == "clear-host" {
                    self.store.set("server", &String::new())?;
                    ui.set_host("".into());
                    ui.set_auth_step(0);
                } else {
                    let step = arg.parse()?;
                    ensure!((0..=4).contains(&step), "未知操作");
                    ui.set_auth_step(step);
                }
            }
            "profile" | "inbox" | "read-all" | "read" | "ledger" | "events" | "setup"
            | "enable" | "disable" | "resend" => self.center_request(ui, action, arg)?,
            "server-reset" => {
                ensure!(
                    self.session.as_ref().is_some_and(|s| s.mode == 1),
                    "请先登录服务器模拟账户"
                );
                ui.set_dialog("重置服务器模拟盘".into());
                ui.set_details("清除服务器模拟仓位、挂单和流水。此操作无法撤销。".into());
                self.prompt = Some(Prompt::ResetServer);
                self.guard_confirmation(ui);
            }
            "connect" | "guest" | "submit-form" | "test-host" => {
                ensure!(self.session.is_none(), "请先退出当前会话");
                let mode = ui.get_login_mode();
                ensure!(action == "connect" || mode == 1, "未知操作");
                let host = ui.get_host().to_string();
                if mode == 1 {
                    let address = crate::session::base(&host)?;
                    if action != "test-host" {
                        self.store.set("server", &address)?;
                    }
                }
                let step = if action == "test-host" {
                    5
                } else {
                    ui.get_auth_step()
                };
                let name = ui.get_login().trim().to_string();
                let pass = ui.get_secret().to_string();
                let code = ui.get_code().to_string();
                Self::clear_form(ui);
                self.set_busy(ui, true);
                let sender = self.feed.clone();
                let guest = action == "guest";
                let public = matches!(action, "submit-form" | "test-host");
                let tag = self.panel_epoch;
                std::thread::spawn(move || {
                    if public {
                        let _ = sender.send(Update::Center(
                            tag,
                            crate::center::public(&host, step, &name, &pass, &code),
                        ));
                    } else {
                        let session = if guest {
                            Session::guest(&host)
                        } else {
                            Session::login(mode, host, name, pass, code)
                        };
                        // A failed initial read must not revoke valid sessions on other devices.
                        let result = session.and_then(|s| {
                            let account = s.account()?;
                            Ok((s, account))
                        });
                        let _ = sender.send(Update::Login(result));
                    }
                });
            }
            "edit-stops" => {
                let Some(Prompt::Position(draft)) = &self.prompt else {
                    bail!("持仓已关闭")
                };
                ensure!(
                    ui.get_mode() < 2 && ui.get_can_edit_stops() && ui.get_need_amount(),
                    "仅支持合约"
                );
                draft.validate(self, ui)?;
                let id = draft.id();
                let local;
                let a = if self.session.is_some() {
                    &self.account
                } else {
                    local = self.local_account();
                    &local
                };
                let (tp, sl) = a.stops.get(id).context("持仓已关闭")?;
                let item = a
                    .positions
                    .iter()
                    .find(|v| v.id == id)
                    .context("持仓已关闭")?;
                let display = |v: Option<D>| {
                    v.map(|d| d.normalize().to_string())
                        .unwrap_or_default()
                        .into()
                };
                ui.set_edit_tp(display(*tp));
                ui.set_edit_sl(display(*sl));
                ui.set_need_amount(false);
                ui.set_can_add(false);
                ui.set_can_edit_stops(false);
                ui.set_editing_stops(true);
                ui.set_amount("".into());
                ui.set_position_error("".into());
                ui.set_confirm_label("保存修改".into());
                ui.set_dialog("修改止盈止损".into());
                ui.set_details(
                    format!(
                        "{}  {}\n留空将取消对应的止盈或止损。",
                        item.title, item.caption
                    )
                    .into(),
                );
                self.prompt = Some(Prompt::EditStops(draft.clone()));
                self.start_confirmation(ui, 120, false);
            }
            "confirm" => {
                let prompt = self.prompt.take().context("请重新确认操作")?;
                self.clear_dialog(ui);
                match prompt {
                    Prompt::Capital(adjustment) => self.apply_capital(ui, *adjustment)?,
                    Prompt::Listed(review) => self.submit_listed(ui, *review).inspect_err(|e| {
                        self.listed.warn(e);
                        self.render_listed(ui);
                    })?,
                    Prompt::Share(quote) => self.submit_share(ui, *quote)?,
                    Prompt::Utility(approval) => self.apply_utility(ui, *approval)?,
                    Prompt::InstallUpdate => self.install_update(ui)?,
                    Prompt::Ai(g, step) => self.ai_confirm(ui, g, step)?,
                    Prompt::AiDelete(i) => self.ai_delete(ui, i)?,
                    Prompt::Logout => {
                        let session = self.session.take().context("请重新登录")?;
                        self.disconnect(ui);
                        self.note(ui, "本地模拟盘已启用");
                        let sender = self.feed.clone();
                        self.set_busy(ui, true);
                        std::thread::spawn(move || {
                            let _ = sender.send(Update::Logout(session.logout()));
                        });
                    }
                    Prompt::EditStops(draft) => {
                        draft.validate(self, ui)?;
                        ensure!(ui.get_mode() < 2, "仅支持合约");
                        self.execute(
                            ui,
                            Operation::Stops(
                                draft.id().into(),
                                optional(ui.get_edit_tp())?,
                                optional(ui.get_edit_sl())?,
                            ),
                        )?;
                    }
                    Prompt::EnableHigh => {
                        ensure!(ui.get_mode() < 2, "直连不支持危险⚠️杠杠");
                        ui.set_high_leverage(true);
                        ui.set_gear("100".into());
                    }
                    Prompt::Risk(order) => {
                        ensure!(
                            ui.get_mode() < 2 && ui.get_high_leverage(),
                            "确认超时，请重新核对订单"
                        );
                        ui.set_risk(true);
                        ui.set_final_risk(true);
                        ui.set_dialog("最终确认 2/2".into());
                        ui.set_details(
                            format!("{}\n再次确认将提交模拟委托。", ui.get_details()).into(),
                        );
                        self.prompt = Some(Prompt::Entry(order));
                        self.guard_confirmation(ui);
                        self.refresh_confirmation(ui);
                    }
                    Prompt::Restore(file) => {
                        ensure!(self.session.is_none(), "请先回到本地模拟");
                        self.rotate_local_authority()?;
                        self.book = self.store.restore(&file)?;
                        self.plot_dirty.set(true);
                        ui.set_backup(self.store.backup_note.clone().into());
                        self.refresh_at = Instant::now();
                        self.note(ui, "已恢复本地模拟账本");
                    }
                    Prompt::ResetServer => self.center_request(ui, "reset-server", "")?,
                    Prompt::Reset => {
                        self.store.snapshot(true)?;
                        ui.set_backup(self.store.backup_note.clone().into());
                        self.rotate_local_authority()?;
                        self.persist(self.book.reset_book())?;
                        self.note(ui, "已重置本地模拟账户");
                    }
                    Prompt::Entry(ready) => self.submit_entry(ui, ready)?,
                    Prompt::Position(draft) => self.submit_position(ui, draft)?,
                    Prompt::Cancel { id, account } => {
                        ensure!(
                            self.identity()? == account
                                && ui.get_mode() == self.session.as_ref().map_or(0, |s| s.mode),
                            "账户或持仓已变化，请重新核对"
                        );
                        self.execute(ui, Operation::Cancel(id))?;
                    }
                }
            }
            _ => bail!("未知操作"),
        }
        if matches!(
            action,
            "layer"
                | "param-up"
                | "param-down"
                | "defaults"
                | "chart-preset"
                | "language"
                | "currency"
                | "theme"
                | "star"
                | "order-unit"
        ) {
            self.personal_settings(ui, action)?;
        }
        self.render(ui);
        Ok(())
    }
}

impl Desk {
    fn clear_form(ui: &MainWindow) {
        ui.set_login("".into());
        ui.set_secret("".into());
        ui.set_code("".into());
        ui.set_setup_secret("".into());
    }
    fn close_center(&mut self, ui: &MainWindow) {
        Self::clear_capital(ui);
        Self::clear_form(ui);
        ui.set_panel(0);
        ui.set_profile("".into());
        ui.set_records(Default::default());
        self.panel_epoch = self.panel_epoch.wrapping_add(1);
        self.hide_at = None;
    }
    fn disconnect(&mut self, ui: &MainWindow) {
        if ui.get_ai_open() {
            self.ai_leave(ui);
        }
        self.close_center(ui);
        self.clear_remote_curve();
        self.session = None;
        self.fill_request = self.fill_request.wrapping_add(1);
        self.plot_dirty.set(true);
        self.clear_funds(ui);
        self.account = Account::default();
        self.account_at = None;
        Self::clear_order(ui);
        ui.set_mode(0);
        self.restore_unit(ui);
        self.personal_render(ui);
        ui.set_unread(-1);
        ui.set_account_search("".into());
        ui.set_auth_step(0);
        ui.set_curve(Default::default());
        ui.set_curve_info("".into());
    }
    fn center_result(&mut self, ui: &MainWindow, tag: u64, result: Result<Reply>) -> Result<()> {
        self.set_busy(ui, false);
        if tag != self.panel_epoch && !matches!(result, Ok(Reply::Reset)) {
            return Ok(());
        }
        match result? {
            Reply::Form(next, notice) => {
                ui.set_auth_step(next);
                self.note(ui, notice);
            }
            Reply::Reset => {
                self.remote.revoke_for_reset();
                self.account_at = None;
                self.account = Account::default();
                self.plot_dirty.set(true);
                self.clear_remote_curve();
                self.sync_at = Instant::now();
                self.close_center(ui);
                self.note(ui, "已重置服务器模拟账户");
            }
            Reply::Done(notice) => self.note(ui, notice),
            Reply::Profile(email, guest, enabled, verified) => {
                ui.set_panel(4);
                ui.set_guest(guest);
                ui.set_verified(verified);
                ui.set_two_factor(enabled);
                ui.set_profile(email.into());
                ui.set_setup_secret("".into());
                self.hide_at = None;
            }
            Reply::Setup(secret) => {
                ui.set_setup_secret(secret.as_str().into());
                self.hide_at = Some(Instant::now() + Duration::from_secs(120));
            }
            Reply::Listing(tab, items, unread) => {
                ui.set_panel(tab);
                ui.set_records(model(items.iter().map(row).collect()));
                if let Some(n) = unread {
                    ui.set_unread(n.min(i32::MAX as u64) as i32);
                }
            }
        }
        Ok(())
    }
    fn center_request(&mut self, ui: &MainWindow, action: &str, arg: &str) -> Result<()> {
        let session = self
            .session
            .clone()
            .filter(|s| s.mode == 1)
            .context("请先登录服务器模拟账户")?;
        if action == "read" {
            use slint::Model;
            ensure!(
                ui.get_panel() == 1 && ui.get_records().iter().any(|r| r.up && r.key == arg),
                "未知操作"
            );
        }
        let value = if matches!(action, "enable" | "disable") {
            let code = ui.get_code().trim().to_string();
            ui.set_code("".into());
            code
        } else {
            arg.to_owned()
        };
        if matches!(action, "inbox" | "ledger" | "events" | "profile") {
            self.close_center(ui);
        }
        let op = action.to_owned();
        let tag = self.panel_epoch;
        let sender = self.feed.clone();
        self.set_busy(ui, true);
        std::thread::spawn(move || {
            let _ = sender.send(Update::Center(tag, session.center(&op, &value)));
        });
        Ok(())
    }
}
impl Drop for Desk {
    fn drop(&mut self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod ui_tests {
    use super::*;
    use slint::{
        platform::{self, software_renderer::MinimalSoftwareWindow, Platform, WindowAdapter},
        ComponentHandle, LogicalSize, Model,
    };
    struct Headless(Rc<MinimalSoftwareWindow>);
    impl Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }

    fn test_window() -> MainWindow {
        let window = MinimalSoftwareWindow::new(Default::default());
        platform::set_platform(Box::new(Headless(window))).unwrap();
        let ui = MainWindow::new().unwrap();
        crate::input::setup(&ui);
        ui.global::<crate::Locale>()
            .on_translate(|s, id| crate::language::translate(&s, id).into());
        ui.show().unwrap();
        ui
    }
    fn snapshot(ui: &MainWindow, name: &str) {
        if let Some(dir) = std::env::var_os("OKX_TEST_PREVIEWS") {
            platform::update_timers_and_animations();
            let buf = ui.window().take_snapshot().unwrap();
            std::fs::write(
                std::path::PathBuf::from(dir).join(format!(
                    "{name}-{}-{}.rgba",
                    buf.width(),
                    buf.height()
                )),
                buf.as_bytes(),
            )
            .unwrap();
        }
    }

    #[test]
    #[ignore = "public A-share feed and Slint screen test"]
    fn live_ashare_screen() {
        let dir = std::env::temp_dir().join(format!(
            "okx-shares-{}",
            chrono::Utc::now().timestamp_micros()
        ));
        let ui = test_window();
        let mut desk = Desk::new(Store::open(&dir).unwrap(), &ui).unwrap();
        ashares::live_screen(&mut desk, &ui, &|name| snapshot(&ui, name));
        drop(desk);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mobile_controls_and_high_risk_order_flow() {
        let dir =
            std::env::temp_dir().join(format!("okx-ui-{}", chrono::Utc::now().timestamp_micros()));
        let ui = test_window();
        let snap = |name: &str| snapshot(&ui, name);
        let store = Store::open(&dir).unwrap();
        let mut legacy = [View::default(); 5];
        legacy[1].group = 3;
        legacy[4].sort = 3;
        store.set("market-views", &legacy).unwrap();
        let mut desk = Desk::new(store, &ui).unwrap();
        assert_eq!(desk.views.len(), 6);
        assert_eq!(desk.views[1].group, 3);
        assert_eq!(desk.views[4], View::default());
        assert_eq!(desk.views[5], View::default());
        desk.views[1] = View::default();
        let key = "0:BTC-USDT-SWAP";
        desk.selected = key.into();
        desk.on_markets(
            &ui,
            0,
            vec![Tick {
                key: key.into(),
                label: "BTC/USDT".into(),
                price: D::from(2000),
                change: 0.,
                volume: 0.,
                units: Some(0.),
                source: 0,
            }],
        )
        .unwrap();
        ashares::exercise(&mut desk, &ui, &snap);
        capital::exercise(&mut desk, &ui, &snap);
        listed::exercise(&mut desk, &ui, &snap);
        desk.render(&ui);
        ui.set_quantity("1".into());
        ui.window().set_size(LogicalSize::new(390., 844.));
        let tap = |x: f32, y: f32| {
            let position = slint::LogicalPosition::new(x, y);
            let button = platform::PointerEventButton::Left;
            ui.window()
                .dispatch_event(platform::WindowEvent::PointerPressed { position, button });
            ui.window()
                .dispatch_event(platform::WindowEvent::PointerReleased { position, button });
            platform::update_timers_and_animations();
        };
        // Android's native input queue and desktop back buttons send Key.Back.
        ui.set_show_sort(true);
        let key_text: SharedString = slint::platform::Key::Back.into();
        ui.window()
            .dispatch_event(platform::WindowEvent::KeyPressed {
                text: key_text.clone(),
            });
        ui.window()
            .dispatch_event(platform::WindowEvent::KeyReleased { text: key_text });
        assert!(!ui.get_show_sort());
        ui.set_unit_picker(true);
        ui.set_pad_target("quantity".into());
        ui.invoke_navigate_back();
        assert!(ui.get_unit_picker() && ui.get_pad_target().is_empty());
        ui.invoke_navigate_back();
        assert!(!ui.get_unit_picker());
        tap(85., 139.);
        assert!(ui.get_editing_text(), "search should focus");
        tap(190., 557.);
        assert!(!ui.get_editing_text(), "tap outside must dismiss input");
        tap(85., 139.);
        tap(344., 23.);
        assert!(!ui.get_editing_text(), "Done should dismiss input");
        home::tests::exercise(&mut desk, &ui, &snap, &tap);
        for (width, height, wide) in [
            (466., 678., false),
            (951., 669., true),
            (669., 951., true),
            (469., 669., false),
            (390., 844., false),
        ] {
            ui.set_right_inset(if width == 951. || width == 466. {
                84.
            } else {
                0.
            });
            ui.window().set_size(LogicalSize::new(width, height));
            desk.render(&ui);
            snap(&format!("home{width}"));
            assert_eq!(ui.get_wide(), wide);
            assert_eq!(ui.get_show_chart(), wide);
            if wide {
                tap(65., 139.);
                assert!(ui.get_editing_text(), "search must start in the left pane");
                tap(65., height - 135.);
                assert!(!ui.get_editing_text());
            }
            assert_eq!(ui.get_quantity(), "1");
        }
        desk.classes.insert("BTC-USDT-SWAP".to_owned(), false);
        desk.action(&ui, "group", "3").unwrap();
        assert_eq!(ui.get_rows().row_count(), 0);
        assert!(!ui.get_selection_visible());
        ui.window().set_size(LogicalSize::new(951., 669.));
        assert!(!ui.get_show_chart());
        desk.action(&ui, "group", "2").unwrap();
        assert_eq!(ui.get_rows().row_count(), 1);
        assert!(ui.get_show_chart());
        ui.window().set_size(LogicalSize::new(390., 844.));
        desk.action(&ui, "sort", "1").unwrap();
        desk.action(&ui, "sort", "1").unwrap();
        assert!(ui.get_ascending());
        assert!(desk.action(&ui, "sort", "7").is_err());
        let persisted = desk
            .store
            .get::<[View; SOURCES.len()]>("market-views")
            .unwrap()
            .unwrap();
        assert_eq!(
            persisted[0],
            View {
                group: 2,
                sort: 1,
                ascending: true
            }
        );
        assert_eq!(persisted[1], View::default());
        assert_eq!(ui.get_quantity(), "1");
        desk.action(&ui, "group", "0").unwrap();
        let now = crate::book::now();
        desk.book.equity_samples = vec![
            (now - 90000, D::from(9890)),
            (now - 3600, D::from(10010)),
            (now - 1800, D::from(10030)),
            (now - 900, D::from(9975)),
        ];
        desk.action(&ui, "page", "0").unwrap();
        desk.action(&ui, "valuation", "open").unwrap();
        assert!(ui.get_valuation_open());
        assert_eq!(ui.get_curve().size().width, 960);
        desk.action(&ui, "valuation", "close").unwrap();
        assert!(!ui.get_valuation_open());
        desk.action(&ui, "page", "3").unwrap();
        desk.action(&ui, "valuation", "open").unwrap();
        for r in 0..5 {
            assert!(ui.get_valuation_open());
            desk.action(&ui, "curve", &r.to_string()).unwrap();
            assert_eq!(ui.get_curve_range(), r);
            assert_eq!(ui.get_curve().size().width, 960);
            assert!(ui
                .get_curve_info()
                .contains(if r == 0 { "-10 USDT" } else { "110 USDT" }));
        }
        assert!(!ui.get_curve_start().is_empty() && !ui.get_curve_end().is_empty());
        snap("valuation");
        desk.action(&ui, "valuation", "close").unwrap();
        assert!(!ui.get_valuation_open());
        snap("equity");
        let available = ui.get_available();
        let original = ui.get_equity();
        desk.action(&ui, "currency", "2").unwrap();
        assert_eq!(ui.get_unit(), "USDT");
        desk.process(&ui, Update::Rate(Ok(D::from(7)))).unwrap();
        desk.render(&ui);
        assert_eq!(ui.get_unit(), "CNY");
        assert_eq!(ui.get_available(), available);
        assert_eq!(
            number(&ui.get_equity()).unwrap(),
            number(&original).unwrap() * D::from(7)
        );
        desk.process(&ui, Update::Rate(Err(anyhow::anyhow!("offline"))))
            .unwrap();
        desk.render(&ui);
        assert!(ui.get_rate_hint().contains("缓存汇率"));
        desk.action(&ui, "currency", "0").unwrap();
        desk.action(&ui, "page", "1").unwrap();
        let headline = "BTC market news with a deliberately long title to exercise the narrow folded display without overlapping the daily price or the order controls";
        desk.process(
            &ui,
            Update::News(
                desk.news_request,
                desk.selected.clone(),
                Ok((
                    "RSS".into(),
                    vec![crate::news::Article {
                        source: "行情资讯".into(),
                        title: headline.into(),
                        link: "https://example.org/market".into(),
                        published: now,
                        summary: "A longer summary should fit the article instead of being cut off in the detail panel.".into(),
                    }],
                )),
            ),
        )
        .unwrap();
        desk.render(&ui);
        assert!(!ui.get_news_open());
        assert_eq!(ui.get_news_rows().row_data(0).unwrap().name, headline);
        snap("mobile-headline");
        desk.action(&ui, "news-open", "").unwrap();
        assert!(ui.get_news_open());
        snap("mobile-news-list");
        let back = Rc::new(std::cell::RefCell::new(SharedString::default()));
        let callback = back.clone();
        ui.on_action(move |key, _| *callback.borrow_mut() = key);
        ui.invoke_navigate_back();
        assert_eq!(back.borrow().as_str(), "news-close");
        desk.action(&ui, &back.borrow(), "").unwrap();
        assert!(!ui.get_news_open());
        desk.bars = (0..55)
            .map(|i| Bar {
                ts: now - i,
                open: 100.,
                close: 101.,
                high: 110.,
                low: 90.,
                volume: 10.,
            })
            .collect();
        desk.action(&ui, "layer", "1").unwrap();
        desk.action(&ui, "param-up", "2").unwrap();
        assert_eq!(
            desk.store
                .get::<Indicators>("chart-indicators")
                .unwrap()
                .unwrap()
                .params[2],
            13
        );
        ui.set_show_indicators(true);
        snap("indicators");
        let draft = (ui.get_quantity(), ui.get_gear(), desk.book.sequence);
        assert!(desk.action(&ui, "chart-preset", "0-0").is_err());
        if let Some(item) = ui.get_chart_presets().row_data(0) {
            desk.action(&ui, "chart-preset", &item.key).unwrap();
            assert_eq!(desk.indicators, desk.updater.content.charts[0].settings());
        }
        assert_eq!(
            draft,
            (ui.get_quantity(), ui.get_gear(), desk.book.sequence)
        );
        ui.set_show_indicators(false);
        desk.action(&ui, "pick", "0.38392857142857145").unwrap();
        assert!(ui.get_limit_order());
        assert_eq!(ui.get_limit_price(), "100");
        desk.action(&ui, "size", "100").unwrap();
        assert!(number(&ui.get_quantity()).unwrap() > D::ZERO);
        Desk::clear_order(&ui);
        ui.set_limit_order(false);
        desk.action(&ui, "defaults", "").unwrap();
        desk.action(&ui, "page", "3").unwrap();
        desk.clear_remote_curve();
        desk.process(&ui, Update::Curve(0, Ok(vec![(now, D::ONE)])))
            .unwrap();
        assert!(desk.remote_samples.is_empty());
        for lang in 0..4 {
            desk.action(&ui, "language", &lang.to_string()).unwrap();
            assert_eq!(ui.get_language(), lang);
            assert_eq!(
                ui.get_words().analysis.as_str(),
                desk.updater.content.copy.analysis[lang as usize]
            );
            desk.action(&ui, "page", "4").unwrap();
            snap(&format!("lang{lang}"));
            assert_eq!(desk.store.get("language").unwrap(), Some(lang));
        }
        desk.action(&ui, "page", "1").unwrap();
        ticket::exercise(&mut desk, &ui, &snap, &tap);
        ui.set_quantity("1".into());
        desk.action(&ui, "language", "0").unwrap();
        let mut act = |op: &str| {
            if op == "confirm" {
                assert!(ui.get_guarded());
                desk.confirm_after = Instant::now() + Duration::from_millis(800);
                assert!(desk.action(&ui, op, "long").is_err());
                assert!(desk.prompt.is_some());
                desk.confirm_after = Instant::now();
            }
            desk.action(&ui, op, "long").unwrap()
        };
        act("leverage");
        assert_eq!(ui.get_dialog(), "开启危险⚠️杠杠");
        assert!(ui.get_details().contains("仅限模拟盘"));
        snap("leverage-enable");
        act("dismiss");
        assert!(!ui.get_high_leverage());
        act("leverage");
        act("confirm");
        assert!(ui.get_high_leverage());
        ui.set_gear("5".into());
        for end in ["cancel", "done"] {
            ui.global::<crate::Editing>()
                .invoke_number("gear".into(), ui.get_gear());
            for k in ["clear", "2", "0", ".", end] {
                ui.invoke_pad_key(k.into());
                if k == "." {
                    snap("pad");
                }
            }
            assert_eq!(
                ui.get_gear().as_str(),
                if end == "done" { "2000" } else { "5" }
            );
            assert_eq!(ui.get_pad_target(), "");
        }
        snap("phone");
        ui.window().set_size(LogicalSize::new(951., 669.));
        ui.set_right_inset(84.);
        snap("unfolded");
        for step in 0..=2 {
            act("order");
            assert!(ui.get_risk());
            if step > 0 {
                act("confirm");
                assert!(ui.get_final_risk());
                snap("risk");
            }
            if step < 2 {
                act("dismiss");
            } else {
                act("confirm");
            }
            let b: Book = Store::open(&dir).unwrap().get("book").unwrap().unwrap();
            assert_eq!(b.positions.len(), usize::from(step == 2));
        }
        act("local");
        desk.action(&ui, "page", "2").unwrap();
        ui.set_tab(0);
        ui.set_account_search("ZZZ".into());
        desk.render(&ui);
        assert_eq!(slint::Model::row_count(&ui.get_rows()), 0);
        ui.set_account_search("btc".into());
        desk.render(&ui);
        assert_eq!(slint::Model::row_count(&ui.get_rows()), 1);
        ui.set_account_search("".into());
        let id = desk.book.positions[0].order.id.to_string();
        for (tp, sl, valid) in [
            ("2100", "1900", true),
            ("1800", "1900", false),
            ("", "", true),
        ] {
            desk.action(&ui, "select", &id).unwrap();
            desk.action(&ui, "edit-stops", "").unwrap();
            assert!(ui.get_editing_stops());
            ui.set_edit_tp(tp.into());
            ui.set_edit_sl(sl.into());
            assert_eq!(desk.action(&ui, "confirm", "").is_ok(), valid);
            assert_eq!(
                desk.book.positions[0].order.tp,
                if tp.is_empty() {
                    None
                } else {
                    Some(D::from(2100))
                }
            );
            assert_eq!(
                desk.book.positions[0].order.sl,
                if sl.is_empty() {
                    None
                } else {
                    Some(D::from(1900))
                }
            );
        }
        ui.set_mode(3);
        assert!(desk.action(&ui, "leverage", "").is_err());
        ui.set_quantity("1".into());
        ui.set_gear("2000".into());
        assert!(desk.action(&ui, "order", "long").is_err());
        ui.set_mode(0);
        ui.set_gear("5".into());
        assert!(!ui.get_high_leverage());
        assert_eq!(ui.get_gear(), "5");
        desk.action(&ui, "page", "4").unwrap();
        ui.set_login("person@example.org".into());
        ui.set_secret("sample".into());
        desk.action(&ui, "auth-step", "2").unwrap();
        assert!(ui.get_login().is_empty() && ui.get_secret().is_empty());
        ui.set_code("example".into());
        let tag = desk.panel_epoch;
        desk.action(&ui, "page", "0").unwrap();
        desk.process(
            &ui,
            Update::Center(
                tag,
                Ok(Reply::Setup(zeroize::Zeroizing::new("hidden".to_owned()))),
            ),
        )
        .unwrap();
        assert!(ui.get_code().is_empty() && ui.get_setup_secret().is_empty());
        ui.set_panel(4);
        let setup_epoch = desk.panel_epoch;
        ui.set_setup_secret("hidden".into());
        desk.suspend_ui(&ui);
        desk.process(
            &ui,
            Update::Center(
                setup_epoch,
                Ok(Reply::Setup(zeroize::Zeroizing::new("late".to_owned()))),
            ),
        )
        .unwrap();
        assert!(ui.get_setup_secret().is_empty());
        ui.set_panel(0);
        assert!(desk.action(&ui, "inbox", "").is_err());
        assert!(desk.action(&ui, "server-reset", "").is_err());
        assistant::exercise(&mut desk, &ui, &snap);
        remote_control::exercise(&mut desk, &ui, &snap);
        let previous = desk.book.clone();
        chart_trades(&mut desk, &ui);
        // Exercise the same command and frame protocol as the iPhone Duo simulator.
        let weak = ui.as_weak();
        ui.on_action(move |action, arg| {
            if action == "page" {
                weak.unwrap().set_page(arg.parse().unwrap());
            }
        });
        let probe = crate::duo_probe::Probe::new(&ui, dir.clone());
        for (i, (width, height, wide)) in [
            (466., 678., false),
            (951., 669., true),
            (466., 678., false),
            (466., 678., false),
            (669., 951., true),
            (951., 669., true),
            (466., 678., false),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 3 {
                std::fs::write(dir.join("trade"), []).unwrap();
            }
            ui.set_right_inset(if width == 669. { 0. } else { 84. });
            ui.window().set_size(LogicalSize::new(width, height));
            desk.render(&ui);
            probe.sample(&ui).unwrap();
            let state: serde_json::Value =
                serde_json::from_slice(&std::fs::read(dir.join("frame.json")).unwrap()).unwrap();
            assert_eq!(state["wide"], wide);
            assert_eq!(state["page"], i32::from(i >= 3));
            assert_eq!(state["searchPreserved"], true);
            let left = ui.get_pane_x() + ui.get_left_col();
            let right = ui.get_pane_x() + ui.get_right_x();
            assert!(right + ui.get_right_col() <= width - ui.get_right_inset());
            if wide {
                assert!(left <= width / 2. && right >= width / 2.);
                assert!(right - left >= 18.);
                assert!(ui.get_left_col().min(ui.get_right_col()) >= 290.);
            } else {
                assert_eq!(ui.get_right_x(), 0.);
                assert_eq!(ui.get_left_col(), ui.get_right_col());
            }
            if i >= 3 {
                assert_eq!(state["draftPreserved"], true);
                assert_eq!(ui.get_chart_markers().row_count(), 2);
                assert_eq!(ui.get_chart_levels().row_count(), 2);
                if !wide {
                    assert!(ui.get_trade_preview_height() > 0.);
                }
                snap(&format!("chart-duo-{i}"));
            }
            assert_eq!(state["serial"], i + 1);
        }
        ui.set_quantity("".into());
        probe.sample(&ui).unwrap();
        let last: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("frame.json")).unwrap()).unwrap();
        assert_eq!(
            last["draftPreserved"], false,
            "probe must not refill a lost draft"
        );
        desk.persist(previous).unwrap();
        desktop_layout(&mut desk, &ui, &tap, &snap);
        desk.action(&ui, "personal", "open").unwrap();
        assert!(ui.get_personal_open());
        snap("personal-duo");
        ui.window().set_size(LogicalSize::new(375., 780.));
        snap("personal-phone");
        ui.set_desktop(true);
        ui.window().set_size(LogicalSize::new(1280., 760.));
        ui.set_personal_addr("192.168.1.20:8444".into());
        snap("personal-pc");
        ui.set_personal_addr("".into());
        ui.set_personal_name("test_user".into());
        ui.set_personal_pass("password-in-test".into());
        desk.action(&ui, "personal", "create").unwrap();
        assert!(desk.personal.active(), "{}", ui.get_personal_info().error);
        assert!(ui.get_personal_pass().is_empty());
        assert!(ui.get_personal_addr().is_empty());
        ui.set_personal_addr("192.168.1.20:8444".into());
        desk.action(&ui, "personal", "address").unwrap();
        snap("personal-signed-in");
        let mut info = ui.get_personal_info();
        info.pairing = true;
        info.note = "请在手机输入同一账号密码，扫码登录。二维码两分钟有效。".into();
        ui.set_personal_info(info);
        ui.set_personal_qr(crate::remote::link::pair::qr("preview-not-a-login-code").unwrap());
        snap("personal-invite");
        desk.personal_render(&ui);
        let guest = desk.book.balance;
        let mut book = desk.book.clone();
        book.balance -= D::from(37);
        desk.persist(book).unwrap();
        desk.action(&ui, "personal", "logout").unwrap();
        assert_eq!(desk.book.balance, guest);
        ui.set_personal_pass("password-in-test".into());
        desk.action(&ui, "personal", "login").unwrap();
        assert_eq!(desk.book.balance, guest - D::from(37));
        desk.action(&ui, "personal", "back").unwrap();
        assert!(desk.action(&ui, "reset", "").is_err());
        assert!(!ui.get_personal_open());
        drop(desk);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn chart_trades(d: &mut Desk, ui: &MainWindow) {
        ui.set_page(0);
        ui.set_source(0);
        ui.set_period(0);
        ui.set_light(false);
        ui.set_flash("".into());
        d.selected = "0:BTC-USDT-SWAP".into();
        let now = crate::book::now();
        d.bars = (0..80)
            .map(|i| {
                let open = 1980. + (i as f64 / 4.).sin() * 32.;
                let close = open + (i as f64).sin() * 12.;
                Bar {
                    ts: now - (79 - i) * 60,
                    open,
                    close,
                    high: open.max(close) + 8.,
                    low: open.min(close) - 6.,
                    volume: (i * 7 % 25 + 1) as f64,
                }
            })
            .collect();
        d.count = 40;
        d.offset = 0;
        d.persist(Book::default()).unwrap();
        d.render(ui);
        assert_eq!(ui.get_chart_levels().row_count(), 0);
        let mut book = d.book.clone();
        book.place(
            Order {
                market: d.selected.clone(),
                qty: 2.into(),
                leverage: 10,
                long: true,
                ..Default::default()
            },
            1980.into(),
        )
        .unwrap();
        book.history[0].time = d.bars[57].ts + 1;
        d.persist(book.clone()).unwrap();
        d.render(ui);
        assert!(ui.get_chart_markers().row_data(0).unwrap().buy);
        assert_eq!(ui.get_chart_levels().row_count(), 2);
        assert!(ui.get_chart_bottom().parse::<f64>().unwrap() < 1800.);
        let top = ui.get_chart_top().parse::<f64>().unwrap();
        let bottom = ui.get_chart_bottom().parse::<f64>().unwrap();
        ui.set_page(1);
        d.choose_price(ui, (12. + (top - 1980.) / (top - bottom) * 320.) / 448.)
            .unwrap();
        assert_eq!(ui.get_limit_price(), "1980");
        ui.set_page(0);
        ui.set_limit_order(false);
        ui.set_limit_price("".into());
        book.close(1, Some(D::ONE), 2000.into(), "平仓").unwrap();
        book.history[1].time = d.bars[73].ts + 10;
        d.persist(book.clone()).unwrap();
        d.render(ui);
        assert!(!ui.get_chart_markers().row_data(1).unwrap().buy);
        assert!(ui
            .get_chart_levels()
            .row_data(0)
            .unwrap()
            .caption
            .contains("+20.00"));
        d.adjust(ui, 0, 1.);
        assert_eq!(ui.get_chart_markers().row_count(), 0);
        d.adjust(ui, 0, -1.);
        let mut closed = book.clone();
        closed.close(1, None, 1999.into(), "平仓").unwrap();
        d.persist(closed).unwrap();
        d.render(ui);
        assert_eq!(ui.get_chart_levels().row_count(), 0);
        assert_eq!(ui.get_chart_markers().row_count(), 3);
        d.persist(book).unwrap();
        let bars = std::mem::take(&mut d.bars);
        let tag = d.fill_request;
        d.refresh_fills();
        d.process(
            ui,
            Update::Fills(
                tag,
                vec![Fill {
                    time_ms: now * 1000,
                    price: 1980.into(),
                    market: d.selected.clone(),
                    buy: true,
                }],
            ),
        )
        .unwrap();
        assert!(d.account.fills.is_empty());
        d.render(ui);
        assert_eq!(ui.get_chart_markers().row_count(), 0);
        assert_eq!(ui.get_chart_levels().row_count(), 0);
        d.bars = bars;
        d.plot(ui);
    }

    // Slint's test platform is installed once. Exercise both form factors on that platform.
    fn desktop_layout(
        desk: &mut Desk,
        ui: &MainWindow,
        tap: &impl Fn(f32, f32),
        snap: &impl Fn(&str),
    ) {
        ui.set_desktop(true);
        ui.set_auth_step(0);
        ui.set_right_inset(0.);
        ui.set_search("".into());
        ui.set_account_search("".into());
        ui.set_source(0);
        ui.set_language(0);
        ui.set_mode(0);
        ui.set_tab(0);
        ui.set_high_leverage(false);
        ui.set_limit_order(true);
        ui.set_limit_price("1995".into());
        ui.set_quantity("0.125".into());
        ui.set_gear("5".into());
        ui.set_tp("".into());
        ui.set_sl("".into());
        ui.set_flash("".into());
        ui.set_light(false);
        let chosen = Rc::new(std::cell::RefCell::new((
            SharedString::default(),
            SharedString::default(),
        )));
        let cb = chosen.clone();
        ui.on_action(move |key, arg| *cb.borrow_mut() = (key, arg));
        let symbols = [
            "BTC", "ETH", "SOL", "XRP", "DOGE", "LINK", "AVAX", "ADA", "DOT", "SUI", "TON", "UNI",
            "LTC", "ARB", "TRX", "FIL", "ATOM", "NEAR", "APT", "XLM", "OP", "WLD",
        ];
        desk.ticks.insert(
            0,
            symbols
                .iter()
                .enumerate()
                .map(|(i, symbol)| Tick {
                    key: format!("0:{symbol}-USDT-SWAP"),
                    label: format!("{symbol}/USDT"),
                    price: D::new(200000 / (1 + i as i64).pow(2), 2),
                    change: ((i as f64 + 1.) * 1.4).sin() * 4.,
                    volume: 1_700_000_000. / (1 + i * i) as f64,
                    units: Some(10000.),
                    source: 0,
                })
                .collect(),
        );
        desk.selected = "0:BTC-USDT-SWAP".into();
        desk.views[0] = View::default();
        desk.received.insert(0, Instant::now());
        desk.bars = (0..125)
            .map(|i| {
                let value =
                    |j: f64| 1880. + j * 0.9 + (j * 0.15).sin() * 15. + (j * 1.3).sin() * 5.;
                let open = value(i as f64);
                let close = value(i as f64 + 1.);
                Bar {
                    ts: crate::book::now() - (125 - i) * 300,
                    open,
                    close,
                    high: open.max(close) + 2.,
                    low: open.min(close) - 1.8,
                    volume: 10. + (i * 17 % 33) as f64,
                }
            })
            .collect();
        desk.count = 88;
        desk.offset = 0;
        desk.plot(ui);
        assert_eq!(ui.get_candle_labels().row_count(), 88);
        let last = ui.get_candle_labels().row_data(87).unwrap();
        assert!(last.starts_with(ui.get_axis_times().row_data(2).unwrap().as_str()));
        desk.adjust(ui, 1, 0.2);
        assert_eq!(ui.get_candle_labels().row_count(), 76);
        assert_ne!(ui.get_candle_labels().row_data(75).unwrap(), last);
        desk.adjust(ui, -1, -1.);
        desk.process(
            ui,
            Update::Depth(
                desk.selected.clone(),
                Ok((0..6)
                    .map(|i| {
                        (
                            format!("{:.1}", 1999.9 - i as f64 * 0.1),
                            format!("{}", 3 + i * 13 % 21),
                            format!("{:.1}", 2000. + i as f64 * 0.1),
                            format!("{}", 4 + i * 7 % 17),
                        )
                    })
                    .collect()),
            ),
        )
        .unwrap();
        assert_eq!(ui.get_bid_sizes().row_count(), 6);
        assert!(ui.get_ask_sizes().iter().all(|n| (0.0..=1.0).contains(&n)));
        ui.window().set_size(LogicalSize::new(1320., 820.));
        desk.action(ui, "page", "0").unwrap();
        assert_eq!(ui.get_rows().row_count(), symbols.len());
        assert!(ui.get_show_chart());
        snap("desktop-markets");
        platform::update_timers_and_animations();
        assert!(
            ui.get_can_switch_page(),
            "desktop shortcuts should be available outside a dialog"
        );
        let shortcut = |digit: &str| {
            let control: SharedString = platform::Key::Control.into();
            for text in [control.clone(), digit.into()] {
                ui.window()
                    .dispatch_event(platform::WindowEvent::KeyPressed { text });
            }
            for text in [digit.into(), control] {
                ui.window()
                    .dispatch_event(platform::WindowEvent::KeyReleased { text });
            }
        };
        shortcut("5");
        assert_eq!(chosen.borrow().0, "page");
        assert_eq!(chosen.borrow().1, "4");
        tap(56., 136.);
        assert_eq!(chosen.borrow().0, "page");
        assert_eq!(chosen.borrow().1, "1");
        desk.action(ui, "page", "1").unwrap();
        // Scroll at the left edge of the chart, not over the price axis.
        let zoom = Rc::new(std::cell::Cell::new(0));
        let step = zoom.clone();
        ui.on_zoom(move |n| step.set(n));
        ui.window()
            .dispatch_event(platform::WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(182., 300.),
                delta_x: 0.,
                delta_y: 20.,
            });
        assert_eq!(zoom.get(), 1);
        ui.set_account_search("exclude-everything".into());
        desk.render(ui);
        assert_eq!(ui.get_rows().row_count(), desk.book.positions.len());
        let id = desk.book.positions[0].order.id.to_string();
        tap(225., 820. - 46. - ui.get_dock_height() + 97.);
        assert_eq!(chosen.borrow().0, "select");
        assert_eq!(chosen.borrow().1, id.as_str());
        desk.action(ui, "select", &id).unwrap();
        assert!(ui.get_need_amount());
        assert!(ui.get_can_edit_stops());
        assert_eq!(desk.book.positions.len(), 1);
        snap("desktop-confirm");
        shortcut("5");
        assert_eq!(chosen.borrow().0, "select", "a dialog owns navigation");
        desk.action(ui, "dismiss", "").unwrap();
        desk.action(ui, "tab", "1").unwrap();
        assert_eq!(ui.get_rows().row_count(), desk.book.pending.len());
        desk.action(ui, "tab", "2").unwrap();
        assert_eq!(ui.get_rows().row_count(), desk.book.history.len());
        let row = ui.get_rows().row_data(0).unwrap();
        desk.action(ui, "select", &row.key).unwrap();
        assert!(ui.get_dialog().is_empty() && ui.get_history_details().contains("变动后余额"));
        snap("desktop-receipt");
        ui.invoke_navigate_back();
        assert!(ui.get_history_details().is_empty());
        desk.action(ui, "tab", "0").unwrap();
        ui.set_account_search("".into());
        for (w, h, depth) in [
            (800., 540., false),
            (1024., 680., false),
            (1320., 820., true),
            (1920., 1080., true),
        ] {
            ui.window().set_size(LogicalSize::new(w, h));
            desk.render(ui);
            assert_eq!(ui.get_depth_column(), depth);
            assert!(ui.get_nav_width() > 0.);
            if depth {
                assert!(ui.get_plot_height() > 320.);
            }
            assert_eq!(ui.get_quantity(), "0.125");
            assert_eq!(ui.get_limit_price(), "1995");
            snap(&format!("desktop-trade-{w}"));
            if w == 1320. {
                ui.window()
                    .dispatch_event(platform::WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(434., 330.),
                    });
                snap("desktop-cursor");
                ui.window()
                    .dispatch_event(platform::WindowEvent::PointerExited);
            }
        }
        ui.window().set_size(LogicalSize::new(1366., 768.));
        desk.action(ui, "language", "1").unwrap();
        ui.set_light(true);
        desk.plot(ui);
        snap("desktop-light");
        desk.action(ui, "language", "0").unwrap();
        ui.set_light(false);
        for (page, name) in [("2", "positions"), ("3", "assets"), ("4", "settings")] {
            desk.action(ui, "page", page).unwrap();
            snap(&format!("desktop-{name}"));
        }
        chain::exercise(desk, ui, snap);
        updater::exercise(desk, ui, snap);
        assert_eq!(ui.get_app_version(), env!("CARGO_PKG_VERSION"));
        assert!(desk.action(ui, "update-apply", "").is_err());
        assert!(desk.action(ui, "update-download", "").is_err());
        snap("agent-settings");
        ui.set_desktop(false);
        ui.window().set_size(LogicalSize::new(390., 844.));
        snap("agent-settings");
        ui.window().set_size(LogicalSize::new(320., 640.));
        snap("agent-settings");
        ui.set_desktop(true);
        ui.window().set_size(LogicalSize::new(1366., 768.));
        ui.set_settings_page(crate::SettingsPage::Updates);
        ui.set_update_version("2.2.0  ·  7.2 MB".into());
        ui.set_update_status("发现新版本".into());
        ui.set_update_notes("优化桌面交易布局和手机快捷配对。".into());
        snap("update-available");
        ui.set_desktop(false);
        ui.window().set_size(LogicalSize::new(390., 844.));
        ui.set_update_running(true);
        ui.set_update_percent(64);
        ui.set_update_status("正在下载".into());
        ui.set_update_downloading(true);
        snap("update-download");
        desk.action(ui, "update-cancel", "").unwrap();
        assert!(!ui.get_update_running());
        assert!(ui.get_update_version().is_empty());
        ui.window().set_size(LogicalSize::new(951., 669.));
        assert!(ui.get_wide());
        assert_eq!(ui.get_nav_width(), 0.);
        assert!(ui.get_plot_height() <= 266.);
        ui.invoke_navigate_back();
        assert_eq!(ui.get_settings_page(), crate::SettingsPage::Overview);
        desk.action(ui, "watch-open", "").unwrap();
        assert_eq!(ui.get_watch_page(), 1);
        assert!(!ui.get_funds_open());
        ui.invoke_navigate_back();
        assert_eq!(chosen.borrow().0, "watch-back");
        desk.action(ui, "watch-back", "").unwrap();
        addresses::exercise(ui, &desk.store, tap, snap);
    }
}
