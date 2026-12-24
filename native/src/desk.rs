use crate::{
    book::{fmt, number, Book, Kind, Order},
    chart,
    market::{self, Bar, Level, Tick, BARS, SOURCES},
    screener::View,
    session::{Account, Item, Operation, Session},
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
        flag: false,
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
    Prices(usize, Result<Vec<Tick>>),
    Classes(Result<HashMap<String, bool>>),
    Curve(u64, Result<Vec<(i64, D)>>),
    Candles(String, i32, Result<Vec<Bar>>),
    Depth(String, Result<Vec<Level>>),
    Login(Result<(Session, Account)>),
    Account(Result<Account>, Vec<String>),
    Trade(Result<()>, String, bool),
}
enum Prompt {
    EnableHigh,
    Risk(Order),
    Trade(Operation),
    Restore(std::path::PathBuf),
    Reset,
}
pub struct Desk {
    store: Store,
    book: Book,
    session: Option<Session>,
    account: Account,
    ticks: HashMap<usize, Vec<Tick>>,
    selected: String,
    stars: HashSet<String>,
    classes: HashMap<String, bool>,
    classes_at: Instant,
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
    confirm_at: Instant,
    account_at: Option<Instant>,
}
impl Desk {
    pub fn new(store: Store, ui: &MainWindow) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (feed, updates) = mpsc::channel();
        let book = store.get("book")?.context("账本不存在")?;
        let stars = store.get("stars")?.unwrap_or_default();
        let classes = store.get("okx-instrument-classes")?.unwrap_or_default();
        let mut views = store
            .get::<[View; SOURCES.len()]>("market-views")?
            .unwrap_or_default();
        for (src, view) in views.iter_mut().enumerate() {
            if !view.valid(src) {
                *view = View::default()
            }
        }
        let lang = store.get::<i32>("language")?.unwrap_or_default();
        ui.set_language(lang.clamp(0, 3));
        ui.set_sources(strings(SOURCES));
        ui.set_times(strings(BARS));
        ui.set_light(store.get("light")?.unwrap_or(false));
        ui.set_host(store.get::<String>("server")?.unwrap_or_default().into());
        let mut ticks = HashMap::new();
        for i in 0..SOURCES.len() {
            if let Some(list) = store.get::<Vec<Tick>>(&format!("cache-{i}"))? {
                ticks.insert(i, list);
            }
        }
        let time = Instant::now();
        let mut d = Self {
            store,
            book,
            stars,
            classes,
            classes_at: time,
            sample_at: time,
            remote_samples: Vec::new(),
            curve_request: 0,
            curve_at: time,
            views,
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
            count: 52,
            offset: 0,
            refresh_at: time,
            details_at: time,
            sync_at: time,
            backup_at: time,
            flash_at: time,
            prompt: None,
            archives: vec![],
            busy: false,
            confirm_at: time,
            account_at: None,
        };
        d.default_tick(ui);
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
        self.ticks.values().flatten().find(|t| t.key == key)
    }
    fn name(&self, key: &str) -> String {
        self.find(key)
            .map(|t| t.label.clone())
            .unwrap_or_else(|| key.to_string())
    }
    fn fresh(&self, t: &Tick) -> bool {
        self.received
            .get(&t.source)
            .is_some_and(|x| x.elapsed().as_secs() < 25)
            || (self.selected == t.key && self.last_ws.is_some_and(|x| x.elapsed().as_secs() < 12))
    }
    fn current(&self, key: &str) -> Result<&Tick> {
        self.find(key)
            .filter(|t| self.fresh(t))
            .context("报价缺失或已过期，请刷新后再交易")
    }
    fn persist(&mut self, mut b: Book) -> Result<()> {
        b.sample_equity(crate::book::now());
        self.store.set("book", &b)?;
        self.book = b;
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
    // Quantity means coins in simulation but contracts for direct exchange orders.
    fn clear_order(ui: &MainWindow) {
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
        let tag = self.epoch.fetch_add(1, Ordering::Relaxed) + 1;
        self.selected = key;
        self.last_ws = None;
        self.offset = 0;
        self.bars.clear();
        Self::clear_order(ui);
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
        chart::draw(ui, &self.bars, self.count, self.offset);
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
        if time >= self.sample_at {
            self.sample_at = time + Duration::from_secs(300);
            if self
                .book
                .positions
                .iter()
                .all(|p| self.current(&p.order.market).is_ok())
            {
                self.persist(self.book.clone())?;
            }
        }
        if ui.get_page() == 3 && ui.get_mode() == 1 && time >= self.curve_at {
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
        });
        Ok(())
    }
    fn on_markets(&mut self, ui: &MainWindow, src: usize, values: Vec<Tick>) -> Result<()> {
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
            Update::Classes(result) => match result {
                Ok(classes) => {
                    self.classes = classes;
                    self.classes_at = Instant::now() + Duration::from_secs(3600);
                    self.store.set("okx-instrument-classes", &self.classes)?;
                }
                Err(_) => self.classes_at = Instant::now() + Duration::from_secs(60),
            },
            Update::Prices(src, res) => {
                self.loading.remove(&src);
                match res {
                    Ok(list) => self.on_markets(ui, src, list)?,
                    Err(err) if src == ui.get_source() as usize => return Err(err),
                    _ => {}
                }
            }
            Update::Candles(key, p, res) if key == self.selected && p == ui.get_period() => {
                self.bars = res?;
                self.store.set(&format!("bars-{key}-{p}"), &self.bars)?;
                self.offset = self.offset.min(self.bars.len().saturating_sub(self.count));
                self.plot(ui);
            }
            Update::Depth(key, res) if key == self.selected => {
                ui.set_levels(model(
                    res?.into_iter()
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
            Update::Login(result) => {
                self.set_busy(ui, false);
                let (session, account) = result?;
                Self::clear_order(ui);
                ui.set_mode(session.mode);
                ui.set_scope(session.label().into());
                self.clear_remote_curve();
                self.session = Some(session);
                self.account = account;
                self.account_at = Some(Instant::now());
                self.sync_at = Instant::now() + Duration::from_secs(20);
                ui.set_page(3);
                self.note(ui, "已连接账户");
            }
            Update::Account(result, found) => {
                self.set_busy(ui, false);
                for id in found {
                    self.store.finish(&id, "synced")?;
                }
                self.account_at = None;
                self.account = result?;
                self.account_at = Some(Instant::now());
            }
            Update::Trade(res, id, submitted) => {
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
            _ => {}
        }
        Ok(())
    }
    pub fn pump(&mut self, ui: &MainWindow) -> Result<()> {
        let time = Instant::now();
        let src = ui.get_source() as usize;
        if self.flash_at.elapsed().as_secs() > 7 {
            ui.set_flash("".into());
        }
        // The instruments endpoint must never delay prices or order processing.
        if src == 0 && time >= self.classes_at {
            self.classes_at = time + Duration::from_secs(60);
            let sender = self.feed.clone();
            std::thread::spawn(move || {
                let _ = sender.send(Update::Classes(market::instruments()));
            });
        }
        if time >= self.refresh_at {
            self.refresh_at = time + Duration::from_secs(12);
            self.fetch(src);
            for s in 0..SOURCES.len() {
                if self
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
        if time >= self.details_at && ui.get_show_chart() {
            self.fetch_detail(ui);
        }
        if self.session.is_some() && self.prompt.is_none() && time >= self.sync_at {
            self.sync(ui)?;
        }
        self.update_equity(ui, time)?;
        if time >= self.backup_at && !ui.get_show_archives() && self.prompt.is_none() {
            self.backup_at = time + Duration::from_secs(600);
            self.store.snapshot(false)?;
            ui.set_backup(self.store.backup_note.clone().into());
        }
        let mut dirty = false;
        while let Ok(update) = self.updates.try_recv() {
            if let Err(err) = self.process(ui, update) {
                self.note(ui, err);
            }
            dirty = true;
        }
        let mut quote = None;
        while let Ok((key, price)) = self.rx.try_recv() {
            if key == self.selected {
                quote = Some(price);
            }
        }
        if let Some(price) = quote {
            if let Some(t) = self
                .ticks
                .get_mut(&src)
                .and_then(|list| list.iter_mut().find(|t| t.key == self.selected))
            {
                t.price = price;
                self.last_ws = Some(time);
                if self
                    .book
                    .positions
                    .iter()
                    .any(|p| p.order.market == self.selected)
                    || self.book.pending.iter().any(|o| o.market == self.selected)
                {
                    let mut b = self.book.clone();
                    b.mark(&self.selected, price)?;
                    if b.history.len() != self.book.history.len() {
                        self.persist(b)?;
                    } else {
                        self.book = b;
                    }
                }
                if let Some(bar) = self.bars.last_mut() {
                    let n = price.to_string().parse::<f64>()?;
                    let length = [60, 300, 900, 1800, 3600, 14400, 86400][ui.get_period() as usize];
                    if crate::book::now() >= bar.ts + length {
                        self.details_at =
                            self.details_at.min(Instant::now() + Duration::from_secs(1));
                    }
                    bar.close = n;
                    bar.low = bar.low.min(n);
                    bar.high = bar.high.max(n);
                    if ui.get_show_chart() {
                        self.plot(ui);
                    }
                }
                dirty = true;
            }
        }
        if dirty {
            self.render(ui);
        }
        self.status(ui);
        Ok(())
    }
    fn status(&self, ui: &MainWindow) {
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
        for p in &b.positions {
            let o = &p.order;
            a.positions.push(Item {
                id: o.id.to_string(),
                title: self.name(&o.market),
                caption: format!(
                    "{} {}× · {}",
                    if o.long { "多" } else { "空" },
                    o.leverage,
                    o.qty
                ),
                detail: format!("均价 {}", fmt(p.entry, 8)),
                value: fmt(p.pnl(), 5),
                gain: p.pnl() >= D::ZERO,
            });
        }
        for o in &b.pending {
            a.orders.push(Item {
                id: o.id.to_string(),
                title: self.name(&o.market),
                caption: format!("{} · {}", if o.long { "买入" } else { "开空" }, o.qty),
                detail: "点击撤单".into(),
                value: fmt(o.limit.unwrap_or_default(), 8),
                gain: o.long,
            });
        }
        for r in b.history.iter().rev().take(100) {
            a.history.push(Item {
                id: r.id.to_string(),
                title: self.name(&r.market),
                caption: r.note.clone(),
                value: fmt(r.change, 6),
                detail: time_label(r.time),
                gain: r.change >= D::ZERO,
            });
        }
        a
    }
    pub fn render(&self, ui: &MainWindow) {
        self.status(ui);
        let page = ui.get_page();
        let src = ui.get_source() as usize;
        let local;
        let a = if self.session.is_some() {
            &self.account
        } else {
            local = self.local_account();
            &local
        };
        ui.set_equity(fmt(a.equity, 4).into());
        ui.set_available(fmt(a.available, 4).into());
        ui.set_pnl(fmt(a.pnl, 4).into());
        ui.set_profit(a.pnl >= D::ZERO);
        if page == 3 && ui.get_mode() < 2 {
            let samples = if ui.get_mode() == 1 {
                &self.remote_samples
            } else {
                &self.book.equity_samples
            };
            chart::draw_equity(ui, samples, a.equity, crate::book::now());
        }
        ui.set_extra(if self.session.is_some() {
            if ui.get_mode() == 1 {
                "服务器模拟账户快照"
            } else {
                "OKX 账户快照 · 数量单位为张"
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
            ui.set_no_classes(view.group >= 2 && self.classes.is_empty());
            let rows = view.rows(
                self.ticks.get(&src).map(Vec::as_slice).unwrap_or_default(),
                &self.classes,
                &self.stars,
                ui.get_only_stars(),
                &ui.get_search(),
            );
            ui.set_selection_visible(rows.iter().any(|t| t.key == self.selected));
            let rows = rows
                .into_iter()
                .map(|t| Row {
                    key: t.key.clone().into(),
                    name: t.label.clone().into(),
                    meta: view
                        .metric(t)
                        .map(turnover)
                        .unwrap_or_else(|| "—".into())
                        .into(),
                    value: fmt(t.price, 8).into(),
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
        } else if page == 2 || page == 3 {
            let data = if page == 3 || ui.get_tab() == 2 {
                &a.history
            } else if ui.get_tab() == 1 {
                &a.orders
            } else {
                &a.positions
            };
            ui.set_rows(model(data.iter().map(row).collect()));
        }
        if page == 1 || page == 0 {
            ui.set_selected(self.selected.clone().into());
            let t = self.tick();
            ui.set_star(self.stars.contains(&self.selected));
            ui.set_symbol(t.map_or("选择交易对", |t| t.label.as_str()).into());
            ui.set_price(
                t.map(|t| fmt(t.price, 8))
                    .unwrap_or_else(|| "—".into())
                    .into(),
            );
            ui.set_rising(t.is_some_and(|t| t.change >= 0.));
            ui.set_change(
                t.map(|t| {
                    if t.source == 4 {
                        t.label.clone()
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
    fn prepare(&mut self, ui: &MainWindow, long: bool) -> Result<()> {
        ensure!(
            self.session.as_ref().is_none_or(Session::can_trade),
            "账户为只读，无法下单"
        );
        let t = self.current(&self.selected)?;
        let swap = t.kind() == Kind::Swap;
        ensure!(
            self.session.is_none() || t.source == 0,
            "联网账户仅支持 OKX 永续合约，请切换市场"
        );
        let direct = ui.get_mode() >= 2;
        let leverage = if swap {
            ui.get_gear()
                .trim()
                .parse::<u32>()
                .context("请输入有效杠杆倍数")?
        } else {
            1
        };
        if leverage > 50 {
            ensure!(!direct, "直连不支持高倍模拟");
            ensure!(ui.get_high_leverage(), "请先开启高倍模拟");
        }
        let o = Order {
            id: 0,
            market: t.key.clone(),
            kind: t.kind(),
            long,
            qty: number(&ui.get_quantity())?,
            limit: if ui.get_limit_order() {
                Some(number(&ui.get_limit_price())?)
            } else {
                None
            },
            leverage,
            high_leverage: leverage > 50,
            cross: swap && ui.get_cross(),
            tp: if swap && !direct {
                optional(ui.get_tp())?
            } else {
                None
            },
            sl: if swap && !direct {
                optional(ui.get_sl())?
            } else {
                None
            },
        };
        let price = o.limit.unwrap_or(t.price);
        o.validate(price)?;
        let side = if long { "买入" } else { "开空" };
        let kind = if o.limit.is_some() {
            "限价"
        } else {
            "市价"
        };
        let unit = if direct {
            "张"
        } else if t.source == 4 {
            "份"
        } else {
            "币"
        };
        let margin = if direct {
            format!("{}× · 以 OKX 实际成交为准", o.leverage)
        } else {
            format!(
                "{}× · 预计占用 {} USDT",
                o.leverage,
                fmt(o.margin(price), 6)
            )
        };
        let warning = if o.high_leverage {
            "\n高倍模拟，价格轻微波动即可强平。"
        } else {
            ""
        };
        let text = format!(
            "{} · {}\n{kind} {side}  {} {unit}  @  {price}\n{margin}{warning}",
            ui.get_scope(),
            t.label,
            o.qty
        );
        self.confirm_at = Instant::now();
        ui.set_details(text.into());
        if o.high_leverage {
            ui.set_risk(true);
            ui.set_dialog("高倍风险确认 1/2".into());
            self.prompt = Some(Prompt::Risk(o));
        } else {
            self.prompt = Some(Prompt::Trade(Operation::Open(o)));
            ui.set_dialog("确认委托".into());
        }
        Ok(())
    }
    fn select(&mut self, ui: &MainWindow, key: &str) -> Result<()> {
        if ui.get_page() == 0 {
            self.choose(ui, key.into());
            if !ui.get_wide() {
                ui.set_page(1);
            }
            return Ok(());
        }
        if ui.get_page() != 2 || ui.get_tab() == 2 {
            return Ok(());
        }
        ensure!(
            self.session.as_ref().is_none_or(Session::can_trade),
            "账户为只读，无法操作"
        );
        let close = ui.get_tab() == 0;
        let local;
        let a = if self.session.is_some() {
            &self.account
        } else {
            local = self.local_account();
            &local
        };
        let list = if close { &a.positions } else { &a.orders };
        let item = list.iter().find(|i| i.id == key).context("记录已更新")?;
        let title = if close {
            "市价平仓"
        } else {
            "撤销委托"
        };
        ui.set_details(
            format!(
                "{} · {}\n{}    {}\n{}",
                ui.get_scope(),
                item.title,
                item.caption,
                item.detail,
                if close {
                    "市价操作以实际成交结果为准"
                } else {
                    "此操作无法撤回"
                }
            )
            .into(),
        );
        ui.set_dialog(title.into());
        ui.set_need_amount(close);
        ui.set_amount("".into());
        ui.set_can_add(
            close
                && ui.get_mode() < 2
                && (ui.get_mode() == 1
                    || self.book.positions.iter().any(|p| {
                        p.order.id.to_string() == key
                            && !p.order.cross
                            && p.order.kind == Kind::Swap
                    })),
        );
        let op = if close {
            Operation::Close(key.into(), None)
        } else {
            Operation::Cancel(key.into())
        };
        self.confirm_at = Instant::now();
        self.prompt = Some(Prompt::Trade(op));
        Ok(())
    }
    fn execute(&mut self, ui: &MainWindow, op: Operation) -> Result<()> {
        if let Operation::Open(ref o) = op {
            ensure!(
                !o.high_leverage || (ui.get_mode() < 2 && ui.get_high_leverage()),
                "直连不支持高倍模拟"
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
            std::thread::spawn(move || {
                let mut submitted = false;
                let result = session.execute(&op, &id, &mut submitted);
                let _ = sender.send(Update::Trade(result, id, submitted));
            });
        } else {
            let mut b = self.book.clone();
            match op {
                Operation::Open(o) => {
                    let price = self.current(&o.market)?.price;
                    b.place(o, price)?;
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
                    b.close(id.parse()?, qty, self.current(key)?.price, "平仓")?;
                }
                Operation::Sync => return Ok(()),
            }
            self.persist(b)?;
            self.note(ui, "模拟操作完成");
        }
        ui.set_quantity("".into());
        Ok(())
    }
    pub fn action(&mut self, ui: &MainWindow, action: &str, arg: &str) -> Result<()> {
        if self.prompt.is_some() && !matches!(action, "dismiss" | "confirm" | "add") {
            bail!("请先完成或取消确认")
        }
        if self.busy
            && matches!(
                action,
                "connect"
                    | "local"
                    | "confirm"
                    | "order"
                    | "add"
                    | "login-mode"
                    | "restore"
                    | "reset"
                    | "select"
            )
        {
            bail!("正在同步账户，请稍候")
        }
        match action {
            "language" => {
                let lang: i32 = arg.parse()?;
                ensure!((0..=3).contains(&lang), "未知语言");
                self.store.set("language", &lang)?;
                ui.set_language(lang);
            }
            "leverage" => {
                ensure!(
                    ui.get_mode() < 2 && matches!(ui.get_source(), 0 | 2),
                    "直连不支持高倍模拟"
                );
                if ui.get_high_leverage() {
                    ui.set_high_leverage(false);
                    ui.set_gear("5".into());
                } else {
                    ui.set_risk(true);
                    ui.set_dialog("开启高倍模拟".into());
                    ui.set_details(
                        "仅限模拟盘。100 / 500 / 1000 / 2000× 下可能瞬间损失全部保证金。".into(),
                    );
                    self.prompt = Some(Prompt::EnableHigh);
                }
            }
            "dismiss" => {
                ui.set_show_archives(false);
                self.prompt = None;
                ui.set_dialog("".into());
                ui.set_risk(false);
                ui.set_final_risk(false);
                ui.set_need_amount(false);
                ui.set_can_add(false);
                ui.set_flash("".into());
            }
            "page" => {
                ui.set_page(arg.parse()?);
                if ui.get_page() == 1 {
                    self.details_at = Instant::now();
                }
                if ui.get_page() >= 2 {
                    self.sync_at = Instant::now();
                }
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
                ui.set_source(arg.parse()?);
                ui.set_search("".into());
                self.default_tick(ui);
                self.refresh_at = Instant::now();
            }
            "filter" => {}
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
                self.store.set("stars", &self.stars)?;
            }
            "period" => {
                ui.set_period(arg.parse()?);
                self.bars = self
                    .store
                    .get(&format!("bars-{}-{}", self.selected, ui.get_period()))?
                    .unwrap_or_default();
                self.offset = 0;
                self.plot(ui);
                self.details_at = Instant::now();
            }
            "refresh" => {
                self.curve_at = Instant::now();
                self.refresh_at = Instant::now();
                self.details_at = Instant::now();
                self.sync_at = Instant::now();
            }
            "theme" => {
                ui.set_light(!ui.get_light());
                self.store.set("light", &ui.get_light())?;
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
                ui.set_details(format!("余额 {} USDT · 持仓 {} · 挂单 {}\n恢复前会备份当前账本。仅替换模拟盘，持仓及挂单收到新行情后将重新撮合。", fmt(b.balance, 6), b.positions.len(), b.pending.len()).into());
                self.prompt = Some(Prompt::Restore(file));
            }
            "reset" => {
                ensure!(self.session.is_none(), "请先回到本地模拟");
                self.prompt = Some(Prompt::Reset);
                ui.set_dialog("重置本地模拟盘".into());
                ui.set_details(
                    "将先保存快照，然后清除当前模拟仓位、委托和流水，恢复 8,000 USDT。".into(),
                );
            }
            "select" => self.select(ui, arg)?,
            "order" => self.prepare(ui, arg == "long")?,
            "login-mode" | "local" => {
                ui.set_login("".into());
                ui.set_secret("".into());
                ui.set_code("".into());
                if action == "local" {
                    self.clear_remote_curve();
                    self.session = None;
                    self.account = Account::default();
                    self.account_at = None;
                    Self::clear_order(ui);
                    ui.set_mode(0);
                    ui.set_scope("本地模拟".into());
                    self.note(ui, "本地模拟盘已启用");
                } else {
                    ui.set_login_mode(arg.parse()?);
                }
            }
            "connect" => {
                ensure!(self.session.is_none(), "请先退出当前会话");
                let mode = ui.get_login_mode();
                let host = ui.get_host().to_string();
                if mode == 1 {
                    self.store.set("server", &crate::session::base(&host)?)?;
                }
                let name = ui.get_login().trim().to_string();
                let pass = ui.get_secret().to_string();
                let code = ui.get_code().to_string();
                ui.set_login("".into());
                ui.set_secret("".into());
                ui.set_code("".into());
                self.set_busy(ui, true);
                let sender = self.feed.clone();
                std::thread::spawn(move || {
                    let result = Session::login(mode, host, name, pass, code).and_then(|session| {
                        let acct = session.account()?;
                        Ok((session, acct))
                    });
                    let _ = sender.send(Update::Login(result));
                });
            }
            "confirm" | "add" => {
                let prompt = self.prompt.take().context("请重新确认操作")?;
                ui.set_dialog("".into());
                ui.set_risk(false);
                ui.set_final_risk(false);
                ui.set_need_amount(false);
                ui.set_can_add(false);
                match prompt {
                    Prompt::EnableHigh => {
                        ensure!(
                            ui.get_mode() < 2 && action == "confirm",
                            "直连不支持高倍模拟"
                        );
                        ui.set_high_leverage(true);
                        ui.set_gear("100".into());
                    }
                    Prompt::Risk(order) => {
                        ensure!(
                            action == "confirm"
                                && ui.get_mode() < 2
                                && ui.get_high_leverage()
                                && self.confirm_at.elapsed().as_secs() < 30,
                            "确认超时，请重新核对订单"
                        );
                        ui.set_risk(true);
                        ui.set_final_risk(true);
                        ui.set_dialog("最终确认 2/2".into());
                        ui.set_details(
                            format!("{}\n再次确认将提交模拟委托。", ui.get_details()).into(),
                        );
                        self.prompt = Some(Prompt::Trade(Operation::Open(order)));
                    }
                    Prompt::Restore(file) => {
                        ensure!(self.session.is_none(), "请先回到本地模拟");
                        self.book = self.store.restore(&file)?;
                        ui.set_backup(self.store.backup_note.clone().into());
                        self.refresh_at = Instant::now();
                        self.note(ui, "已恢复本地模拟账本");
                    }
                    Prompt::Reset => {
                        self.store.snapshot(true)?;
                        ui.set_backup(self.store.backup_note.clone().into());
                        self.persist(Book::default())?;
                        self.note(ui, "已重置本地模拟账户");
                    }
                    Prompt::Trade(op) => {
                        ensure!(
                            self.confirm_at.elapsed().as_secs() < 30,
                            "确认超时，请重新核对订单"
                        );
                        let final_op = match op {
                            Operation::Close(id, _) if action == "add" => {
                                Operation::Margin(id, number(&ui.get_amount())?)
                            }
                            Operation::Close(id, _) => {
                                Operation::Close(id, optional(ui.get_amount())?)
                            }
                            other => other,
                        };
                        self.execute(ui, final_op)?;
                    }
                }
            }
            _ => bail!("未知操作"),
        }
        self.render(ui);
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

    #[test]
    fn mobile_controls_and_high_risk_order_flow() {
        let dir =
            std::env::temp_dir().join(format!("okx-ui-{}", chrono::Utc::now().timestamp_micros()));
        let window = MinimalSoftwareWindow::new(Default::default());
        platform::set_platform(Box::new(Headless(window))).unwrap();
        let ui = MainWindow::new().unwrap();
        crate::input::setup(&ui);
        ui.global::<crate::Locale>()
            .on_translate(|s, id| crate::language::translate(&s, id).into());
        ui.show().unwrap();
        let snap = |name: &str| {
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
        };
        let mut desk = Desk::new(Store::open(&dir).unwrap(), &ui).unwrap();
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
        tap(85., 139.);
        assert!(ui.get_editing_text(), "search should focus");
        tap(190., 557.);
        assert!(!ui.get_editing_text(), "tap outside must dismiss input");
        tap(85., 139.);
        tap(344., 23.);
        assert!(!ui.get_editing_text(), "Done should dismiss input");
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
            (now - 90000, D::from(7890)),
            (now - 3600, D::from(8010)),
            (now - 1800, D::from(8030)),
            (now - 900, D::from(7975)),
        ];
        desk.action(&ui, "page", "3").unwrap();
        for r in 0..5 {
            desk.action(&ui, "curve", &r.to_string()).unwrap();
            assert_eq!(ui.get_curve_range(), r);
            assert_eq!(ui.get_curve().size().width, 960);
            assert!(ui
                .get_curve_info()
                .contains(if r == 0 { "-10 USDT" } else { "110 USDT" }));
        }
        snap("equity");
        desk.clear_remote_curve();
        desk.process(&ui, Update::Curve(0, Ok(vec![(now, D::ONE)])))
            .unwrap();
        assert!(desk.remote_samples.is_empty());
        for lang in 0..4 {
            desk.action(&ui, "language", &lang.to_string()).unwrap();
            assert_eq!(ui.get_language(), lang);
            desk.action(&ui, "page", "4").unwrap();
            snap(&format!("lang{lang}"));
            assert_eq!(desk.store.get("language").unwrap(), Some(lang));
        }
        desk.action(&ui, "page", "1").unwrap();
        let mut act = |op: &str| desk.action(&ui, op, "long").unwrap();
        act("leverage");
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
        ui.set_language(0);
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
        ui.set_mode(3);
        assert!(desk.action(&ui, "leverage", "").is_err());
        ui.set_quantity("1".into());
        ui.set_gear("2000".into());
        assert!(desk.action(&ui, "order", "long").is_err());
        ui.set_mode(0);
        ui.set_gear("5".into());
        assert!(!ui.get_high_leverage());
        assert_eq!(ui.get_gear(), "5");
        drop(desk);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
