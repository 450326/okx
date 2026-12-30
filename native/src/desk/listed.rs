//! Live paper quotes, settlement and order review. No Session or exchange order routing.
use super::*;
use crate::{
    book::{
        listed::{Action, Cost, Holding, Trade},
        now,
    },
    derivatives::{
        self as data,
        catalog::{self, Batch, Market, Reference},
        clock, Product, Quote, Venue,
    },
    ListedInfo,
};
use zeroize::Zeroizing;

const FRESH: &str = "等待实时行情，旧报价不可成交";
const STALE: &str = "持仓或行情已变化，请重新确认";
const LOCAL: &str = "请先回到本地模拟";
#[derive(Default)]
pub(super) struct Panel {
    generation: u64,
    market: Market,
    pending: Vec<Market>,
    missing: Vec<&'static str>,
    page: usize,
    more: bool,
    references: Vec<Reference>,
    reference: Option<Reference>,
    product: Product,
    holdings: bool,
    loading: bool,
    quotes: Vec<Quote>,
    selected: Option<Quote>,
    id: Option<u64>,
    gear: u32,
    note: String,
    error: bool,
    updated: Option<Instant>,
    stream: data::live::Stream,
    account: String,
    key: Option<Zeroizing<String>>,
    settlement: Option<Receiver<Vec<(Holding, Result<D>)>>>,
    settle_after: Option<Instant>,
    cursor: usize,
    settlement_errors: std::collections::HashMap<u64, String>,
    redraw: Option<Instant>,
    last_mark_save: Option<Instant>,
    owner: String,
}
#[derive(PartialEq)]
pub(super) struct Review {
    trade: Trade,
    cost: Cost,
    identity: String,
    sequence: u64,
    generation: u64,
    holding: Option<Holding>,
}
fn usd(v: D) -> String {
    format!("{} USDT", fmt(v, 8))
}
fn date(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}
fn source(v: Venue, p: Product) -> &'static str {
    match v {
        Venue::China => "境内合约 · 逐笔成交价 · 到期按标的收盘价模拟",
        Venue::Deribit => "Deribit · USDC 线性合约，按标记价模拟",
        Venue::Taifex => "台指月合约 · 选中后接入盘中成交价",
        Venue::Cme => "美股股指近季 · 需 Massive 实时权限",
        Venue::Massive if p == Product::Future => "Massive · 实时买卖中间价 · 需期货权限",
        Venue::Massive => "美股期权 · 代码 [日期 行权价] · 需实时权限",
    }
}
fn directory_title(m: Market, p: Product) -> &'static str {
    match m {
        Market::All => "多市场行情 · 选择市场可查更多合约",
        Market::Crypto => source(Venue::Deribit, p),
        Market::Taiwan => source(Venue::Taifex, p),
        Market::Massive => source(Venue::Massive, p),
        Market::Overseas | Market::Us if p == Product::Future => {
            "海外期货 · 美股股指、金属、能源、农产品"
        }
        Market::Overseas | Market::Us => "美股期权 · 输入标的或代码 日期 行权价",
        Market::Index => "中金所 · 沪深300、上证50、中证500、中证1000",
        Market::Goods => "商品合约 · 输入名称或代码查询行情",
        Market::Funds if p == Product::Future => "中金所 · 国债期货行情",
        Market::Funds => "沪深 ETF · 输入标的代码查询期权链",
    }
}
fn amount(ui: &MainWindow) -> Result<u32> {
    let s = ui.get_listed_qty();
    ensure!(
        s.len() <= 6 && s.bytes().all(|c| c.is_ascii_digit()),
        "请输入整张数量"
    );
    s.parse().context("请输入整张数量")
}
impl Panel {
    fn clear_selection(&mut self, ui: &MainWindow) {
        self.selected = None;
        self.reference = None;
        self.id = None;
        self.gear = 1;
        ui.set_listed_qty("1".into());
        ui.set_listed_key("".into());
    }
    fn reset_data(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.quotes.clear();
        self.references.clear();
        self.pending.clear();
        self.missing.clear();
        self.page = 1;
        self.more = false;
        self.loading = false;
        self.note.clear();
        self.error = false;
    }
    pub(super) fn warn(&mut self, e: impl ToString) {
        self.note = e.to_string();
        self.error = true;
    }
    fn has_quote(&self, q: &Quote) -> bool {
        !self.loading && self.stream.fresh(q)
    }
    pub(super) fn disconnect(&mut self) {
        self.stream = Default::default();
        self.key = None;
        self.settlement = None;
        self.settle_after = None;
        self.settlement_errors.clear();
        self.account.clear();
    }
    fn connect(&mut self, ui: &MainWindow) -> Result<()> {
        let key = Zeroizing::new(ui.get_listed_key().to_string());
        ui.set_listed_key("".into());
        if !key.is_empty() {
            ensure!(
                (8..=256).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic()),
                "请填写有效的 Massive API Key"
            );
            self.key = Some(key);
            self.stream = Default::default();
            self.settle_after = None;
            self.settlement_errors.clear();
        }
        Ok(())
    }
}

impl Desk {
    pub(super) fn close_listed(&mut self, ui: &MainWindow) {
        if !ui.get_listed_open() {
            return;
        }
        ui.set_listed_open(false);
        self.listed.reset_data();
        self.listed.clear_selection(ui);
        self.listed.holdings = false;
        self.listed.owner.clear();
        if self.book.listed.is_empty() {
            self.listed.disconnect();
        }
        ui.set_listed_query("".into());
        ui.set_listed_symbol("".into());
        ui.set_listed_rows(Default::default());
        ui.set_listed_info(Default::default());
        ui.invoke_finish_edit();
    }
    fn listed_access(&self, ui: &MainWindow) -> Result<()> {
        ensure!(
            ui.get_mode() == 0 && self.session.is_none() && !self.busy,
            LOCAL
        );
        ensure!(
            ui.get_listed_open() && self.identity()? == self.listed.owner,
            STALE
        );
        Ok(())
    }
    fn listed_holding(&self) -> Option<&Holding> {
        let id = self.listed.id?;
        self.book.listed.iter().find(|p| p.id == id)
    }
    fn list_contracts(&self, ui: &MainWindow) {
        let p = &self.listed;
        let needle = ui.get_listed_query().trim().to_ascii_uppercase();
        let matches = |q: &Quote| {
            needle.is_empty()
                || format!(
                    "{} {} {} {}",
                    q.symbol,
                    q.desc(),
                    date(q.expiry),
                    q.venue.name()
                )
                .to_ascii_uppercase()
                .contains(&needle)
        };
        let result = if p.holdings {
            self.book
                .listed
                .iter()
                .rev()
                .filter(|h| matches(&h.quote))
                .map(|h| Row {
                    key: h.id.to_string().into(),
                    name: h.quote.desc().into(),
                    meta: format!("{} · {}", h.quote.venue.name(), date(h.quote.expiry)).into(),
                    value: fmt(h.pnl(), 6).into(),
                    flag: true,
                    up: h.pnl() >= D::ZERO,
                    detail: if now() >= h.quote.expiry {
                        "待结算".into()
                    } else {
                        format!("{} · {} 张", h.side(), h.qty).into()
                    },
                    ..Default::default()
                })
                .collect()
        } else {
            // Put one contract from each source on the first screen, even with long option chains.
            let mut rows = Vec::new();
            let mut rank = std::collections::HashMap::new();
            for q in p.quotes.iter().filter(|q| matches(q)) {
                let group = match q.venue {
                    Venue::China if q.root.len() == 6 => "沪深ETF",
                    Venue::China => "中金所",
                    Venue::Deribit => "加密",
                    Venue::Taifex => "台期所",
                    _ => q.venue.name(),
                };
                let i = rank.entry(group).or_insert(0usize);
                rows.push((
                    *i,
                    group,
                    Row {
                        key: q.key().into(),
                        name: q.desc().into(),
                        meta: format!("{} · {}", group, date(q.expiry)).into(),
                        value: format!("{} {}", fmt(q.price, 12), q.venue.unit()).into(),
                        detail: format!("× {}", q.face.normalize()).into(),
                        ..Default::default()
                    },
                ));
                *i += 1;
            }
            for r in &p.references {
                if !needle.is_empty()
                    && !format!("{} {} {} {}", r.name, r.symbol, r.exchange, r.underlying)
                        .to_ascii_uppercase()
                        .contains(&needle)
                {
                    continue;
                }
                let i = rank.entry(r.exchange).or_insert(0);
                rows.push((
                    *i,
                    r.exchange,
                    Row {
                        key: r.key.as_str().into(),
                        name: r.name.as_str().into(),
                        meta: format!("{} · {}", r.exchange, r.symbol).into(),
                        value: format!("{} {}", fmt(r.price, 10), r.unit).into(),
                        detail: "仅行情".into(),
                        ..Default::default()
                    },
                ));
                *i += 1;
            }
            if p.market == Market::All || p.market == Market::Overseas {
                rows.sort_by_key(|(i, group, _)| {
                    (
                        *i,
                        match *group {
                            "中金所" => 0,
                            "沪深ETF" | "CME" | "OPR" => 1,
                            "台期所" => 2,
                            "加密" => 4,
                            _ => 3,
                        },
                    )
                });
            }
            rows.into_iter().map(|(_, _, row)| row).collect()
        };
        ui.set_listed_rows(model(result));
    }
    fn current_trade(&self, ui: &MainWindow, short: bool) -> Result<Trade> {
        let p = &self.listed;
        self.listed_access(ui)?;
        self.personal.can_write()?;
        let q = p.selected.as_ref().context(FRESH)?;
        ensure!(now() < q.expiry, "已到期，等待自动结算");
        let (qty, action) = if let Some(id) = p.id {
            ensure!(!short, STALE);
            let h = self.listed_holding().context(STALE)?;
            ensure!(h.quote == *q, STALE);
            (amount(ui)?, Action::Reduce(id))
        } else {
            self.ensure_open_allowed()?;
            ensure!(!p.holdings, "合约已到期，请刷新");
            (
                amount(ui)?,
                Action::Open {
                    long: !short,
                    leverage: p.gear,
                },
            )
        };
        if !p.has_quote(q) {
            if matches!(q.venue, Venue::Massive | Venue::Cme) && p.key.is_none() {
                bail!("请连接 Massive 实时数据");
            }
            bail!(p.stream.message(q).unwrap_or(FRESH));
        }
        Ok(Trade {
            quote: q.clone(),
            qty,
            action,
        })
    }
    // Live feeds and expiry processing are independent of the visible page.
    pub(super) fn pump_listed(&mut self, ui: &MainWindow) {
        if self
            .listed
            .updated
            .is_some_and(|t| t.elapsed() < Duration::from_millis(220))
        {
            return;
        }
        self.listed.updated = Some(Instant::now());
        if !ui.get_listed_open() && self.book.listed.is_empty() {
            if !self.listed.account.is_empty() {
                self.listed.disconnect();
            }
            return;
        }
        let local = ui.get_mode() == 0 && self.session.is_none();
        let identity = if local { self.identity().ok() } else { None };
        if ui.get_listed_open() && identity.as_ref() != Some(&self.listed.owner) {
            if matches!(self.prompt, Some(Prompt::Listed(_))) {
                self.dismiss_prompt(ui)
            }
            self.close_listed(ui);
        }
        if identity.as_ref() != Some(&self.listed.account) {
            self.listed.disconnect();
            let Some(id) = identity else { return };
            self.listed.account = id;
        }
        if self.busy {
            return;
        }
        if let Err(e) = self.monitor_listed(ui) {
            self.listed.warn(e);
        }
    }
    fn monitor_listed(&mut self, ui: &MainWindow) -> Result<()> {
        let writable = self.personal.can_write().is_ok();
        let t = now();
        let mut changed = false;
        if writable {
            let result = self.listed.settlement.as_ref().map(|rx| rx.try_recv());
            match result {
                Some(Ok(rows)) => {
                    self.listed.settlement = None;
                    changed = self.apply_settlements(ui, rows)?;
                }
                Some(Err(mpsc::TryRecvError::Disconnected)) => self.listed.settlement = None,
                _ => {}
            }
            if self.listed.settlement.is_none()
                && self.listed.settle_after.is_none_or(|v| v <= Instant::now())
            {
                self.request_settlements(t);
            }
        }
        let p = &mut self.listed;
        let mut watched: Vec<_> = self.book.listed.iter().map(|h| h.quote.clone()).collect();
        if let Some(q) = &p.selected {
            watched.push(q.clone())
        }
        p.stream.configure(watched, p.key.as_ref());
        let prices = p.stream.prices();
        if writable && !prices.is_empty() && !self.book.listed.is_empty() {
            let mut b = self.book.clone();
            if b.mark_listed(&prices, t)? {
                let count = self.book.listed.len() - b.listed.len();
                // Every mark is checked for liquidation. Coalesce mark-only disk and sync writes.
                if count > 0
                    || self
                        .listed
                        .last_mark_save
                        .is_none_or(|x| x.elapsed() >= Duration::from_secs(5))
                {
                    Store::check_book(&b)?;
                    self.persist(b)?;
                    self.listed.last_mark_save = Some(Instant::now());
                } else {
                    self.book = b;
                }
                changed = true;
                if count > 0 {
                    self.listed
                        .warn(format!("{count} 笔期货已逐仓强平，请查看交易记录"));
                }
            }
        }
        if changed {
            self.render(ui);
        }
        if !ui.get_listed_open() {
            return Ok(());
        }
        if let Some(h) = self.listed_holding() {
            self.listed.selected = Some(h.quote.clone());
        } else if self.listed.id.is_some() {
            self.listed.clear_selection(ui);
            if matches!(self.prompt, Some(Prompt::Listed(_))) {
                self.dismiss_prompt(ui)
            }
        } else if let Some(prev) = &self.listed.selected {
            if let Some(new) = prices.iter().find(|q| q.same_spec(prev)) {
                self.listed.selected = Some(new.clone());
            }
        }
        let p = &mut self.listed;
        if (changed && p.holdings)
            || p.redraw
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(1))
        {
            p.redraw = Some(Instant::now());
            for q in &mut p.quotes {
                if let Some(new) = prices.iter().find(|v| v.same_spec(q)) {
                    q.clone_from(new)
                }
            }
            if p.holdings || !prices.is_empty() {
                self.list_contracts(ui)
            }
        }
        self.render_listed(ui);
        Ok(())
    }
    fn request_settlements(&mut self, t: i64) {
        let p = &mut self.listed;
        let mut pending: Vec<_> = self
            .book
            .listed
            .iter()
            .filter(|h| {
                h.quote.expiry <= t
                    && (p.key.is_some()
                        || matches!(h.quote.venue, Venue::Deribit | Venue::Taifex | Venue::China))
            })
            .cloned()
            .collect();
        p.settlement_errors
            .retain(|id, _| pending.iter().any(|h| h.id == *id));
        if pending.is_empty() {
            return;
        }
        // Rotate bounded groups so an unpublished session cannot starve another contract.
        let len = pending.len();
        pending.rotate_left(p.cursor % len);
        let mut batch: Vec<(Quote, Vec<Holding>)> = Vec::new();
        for h in pending {
            if let Some((_, lots)) = batch.iter_mut().find(|(q, _)| q.same_spec(&h.quote)) {
                lots.push(h);
            } else if batch.len() < 4 {
                batch.push((h.quote.clone(), vec![h]))
            }
        }
        let selected = batch.iter().map(|(_, lots)| lots.len()).sum::<usize>();
        p.cursor = p.cursor.wrapping_add(selected);
        p.settle_after =
            Some(Instant::now() + Duration::from_secs(if selected < len { 5 } else { 60 }));
        let key = p.key.clone();
        let (tx, rx) = mpsc::channel();
        p.settlement = Some(rx);
        std::thread::spawn(move || {
            let mut rows = Vec::new();
            for (q, lots) in batch {
                let result = data::settle::settlement(&q, key.as_ref().map(|k| k.as_str()));
                for h in lots {
                    rows.push((
                        h,
                        result.as_ref().copied().map_err(|e| anyhow::anyhow!("{e}")),
                    ));
                }
            }
            let _ = tx.send(rows);
        });
    }
    fn apply_settlements(
        &mut self,
        ui: &MainWindow,
        rows: Vec<(Holding, Result<D>)>,
    ) -> Result<bool> {
        ensure!(
            ui.get_mode() == 0
                && self.session.is_none()
                && !self.busy
                && self.identity()? == self.listed.account,
            STALE
        );
        self.personal.can_write()?;
        let mut b = self.book.clone();
        let t = now();
        for (h, result) in rows {
            if t < h.quote.expiry || !b.listed.contains(&h) {
                continue;
            }
            let px = match result {
                Ok(px) => px,
                Err(e) => {
                    self.listed.settlement_errors.insert(h.id, e.to_string());
                    continue;
                }
            };
            b.execute_listed(
                &Trade {
                    quote: h.quote,
                    qty: h.qty,
                    action: Action::Settle(h.id, px),
                },
                t,
            )?;
        }
        let count = self.book.listed.len() - b.listed.len();
        if count == 0 {
            return Ok(false);
        }
        Store::check_book(&b)?;
        self.persist(b)?;
        self.listed.note = format!("{count} 笔到期合约已自动结算，请查看交易记录");
        self.listed.error = false;
        self.note(ui, self.listed.note.clone());
        Ok(true)
    }
    pub(super) fn render_listed(&self, ui: &MainWindow) {
        if !ui.get_listed_open() {
            return;
        }
        let p = &self.listed;
        let mut info = ListedInfo {
            venue: p.market as i32,
            has_more: p.more,
            has_prev: p.page > 1,
            product: p.product as i32,
            holdings: p.holdings,
            loading: p.loading,
            available: usd(self.book.free()).into(),
            note: p.note.as_str().into(),
            error: p.error,
            count: self.book.listed.len() as i32,
            leverage: p.gear as i32,
            source: directory_title(p.market, p.product).into(),
            estimate: "—".into(),
            fee: "—".into(),
            ..Default::default()
        };
        if !p.missing.is_empty()
            && !p.holdings
            && p.selected.is_none()
            && p.reference.is_none()
            && p.note.is_empty()
        {
            info.note = format!("暂无行情 · {}", p.missing.join(" / ")).into();
        }
        if let Some(r) = &p.reference {
            info.selected = true;
            info.indicative = true;
            info.has_us_query = r.us_query.is_some();
            info.focus_key = r.key.as_str().into();
            info.contract = r.name.as_str().into();
            info.symbol = format!("{} · {}", r.exchange, r.symbol).into();
            info.as_of = clock(r.at).into();
            info.price = fmt(r.price, 12).into();
            info.currency = r.unit.into();
            info.underlying = r.underlying.as_str().into();
        } else if let Some(q) = &p.selected {
            info.selected = true;
            info.needs_key = matches!(q.venue, Venue::Cme | Venue::Massive);
            info.currency = q.venue.unit().into();
            info.feed = source(q.venue, q.product).into();
            info.closing = p.id.is_some();
            info.expired = q.expiry <= now() && info.closing;
            info.focus_key = p.id.map_or_else(|| q.key(), |id| id.to_string()).into();
            info.contract = q.desc().into();
            info.symbol = format!("{} · {}", q.venue.name(), q.symbol).into();
            info.price = fmt(q.price, 12).into();
            info.expiry = clock(q.expiry).into();
            let clock = chrono::DateTime::from_timestamp(q.at, 0)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default();
            info.as_of =
                format!("{} · {clock}", if p.has_quote(q) { "实时" } else { "快照" }).into();
            info.face = format!("× {}", q.face.normalize()).into();
            info.rate = format!("1 USDT ≈ {} {}", fmt(q.fx, 8), q.venue.unit()).into();
            if let Some(h) = self.listed_holding() {
                info.position = format!(
                    "{} {}× · {} 张 · 均价 {} · 盈亏 {}",
                    h.side(),
                    h.leverage,
                    h.qty,
                    h.entry,
                    usd(h.pnl())
                )
                .into();
            }
            match self
                .current_trade(ui, false)
                .and_then(|t| self.book.listed_cost(&t, now()))
            {
                Ok(c) => {
                    info.estimate = usd(c.reserve).into();
                    info.fee = usd(c.fee).into();
                    let total = c.fee + c.reserve;
                    info.can_submit = info.closing || total <= self.book.free();
                    if info.can_submit && !info.closing {
                        info.remaining = usd(self.book.free() - total).into();
                    }
                    info.result = if info.closing {
                        format!("预计净盈亏  {}", usd(c.pnl - c.fee))
                    } else if info.can_submit {
                        format!("合计占用  {}", usd(total))
                    } else {
                        format!("余额不足，还差 {}", usd(total - self.book.free()))
                    }
                    .into();
                }
                Err(e) => {
                    info.result = if info.expired {
                        let msg =
                            if matches!(q.venue, Venue::Cme | Venue::Massive) && p.key.is_none() {
                                "请连接 Massive 自动结算"
                            } else {
                                p.id.and_then(|id| p.settlement_errors.get(&id))
                                    .map(String::as_str)
                                    .unwrap_or("等待自动结算")
                            };
                        msg.into()
                    } else if p.loading {
                        "正在刷新行情…".into()
                    } else {
                        e.to_string().into()
                    }
                }
            }
        }
        ui.set_listed_info(info);
    }
    fn request_listed(&mut self, ui: &MainWindow) -> Result<()> {
        self.load_page(ui, 1)
    }
    fn load_page(&mut self, ui: &MainWindow, page: usize) -> Result<()> {
        self.listed_access(ui)?;
        let p = &mut self.listed;
        ensure!(!p.loading, "正在加载行情");
        let product = p.product;
        if p.market == Market::Massive {
            p.connect(ui)?;
            ensure!(p.key.is_some(), "请填写有效的 Massive API Key");
        }
        let input = ui.get_listed_symbol().to_string();
        p.clear_selection(ui);
        p.reset_data();
        p.page = page;
        p.loading = true;
        p.pending = p.market.sources(product);
        let tag = p.generation;
        for &market in &p.pending {
            let channel = self.feed.clone();
            let key = if market == Market::Massive {
                p.key.clone().unwrap_or_default()
            } else {
                Zeroizing::default()
            };
            let input = input.clone();
            std::thread::spawn(move || {
                let result = catalog::fetch(market, product, &input, page, key);
                let _ = channel.send(Update::Listed(tag, market, result));
            });
        }
        Ok(())
    }
    pub(super) fn receive_listed(
        &mut self,
        ui: &MainWindow,
        tag: u64,
        market: Market,
        result: Result<Batch>,
    ) -> Result<()> {
        if !ui.get_listed_open()
            || self.listed.generation != tag
            || !self.listed.pending.contains(&market)
        {
            return Ok(());
        }
        if self.listed_access(ui).is_err() {
            self.close_listed(ui);
            return Ok(());
        }
        let p = &mut self.listed;
        p.pending.retain(|m| *m != market);
        p.loading = !p.pending.is_empty();
        match result {
            Ok(batch) => {
                if market == p.market {
                    p.more = batch.more;
                }
                p.quotes.extend(batch.quotes);
                p.references.extend(batch.references);
            }
            Err(_)
                if p.market == Market::All
                    || (p.market == Market::Overseas && p.product == Product::Future) =>
            {
                p.missing.push(market.title(p.product))
            }
            Err(e) => p.warn(e),
        }
        self.list_contracts(ui);
        self.render_listed(ui);
        Ok(())
    }
    fn listed_review(&self, ui: &MainWindow, short: bool) -> Result<Review> {
        ensure!(
            ui.get_pad_target().is_empty() && !self.listed.loading,
            "请先完成输入"
        );
        let trade = self.current_trade(ui, short)?;
        let cost = self.book.listed_cost(&trade, now())?;
        if matches!(trade.action, Action::Open { .. }) {
            ensure!(self.book.free() >= cost.reserve + cost.fee, "可用余额不足")
        }
        Ok(Review {
            trade,
            cost,
            identity: self.identity()?,
            sequence: self.book.sequence,
            generation: self.listed.generation,
            holding: self.listed_holding().cloned(),
        })
    }
    fn review_listed(&mut self, ui: &MainWindow, short: bool) -> Result<()> {
        let r = self.listed_review(ui, short)?;
        let c = &r.cost;
        let q = &r.trade.quote;
        let terms = match r.trade.action {
            Action::Open { leverage, .. } => format!(
                "{} · {}×     {}",
                if q.product == Product::Future {
                    "逐仓保证金"
                } else {
                    "全额权利金"
                },
                leverage,
                usd(c.reserve)
            ),
            Action::Reduce(id) => format!("持仓 #{id} · 预计盈亏 {}", usd(c.pnl)),
            Action::Settle(..) => bail!("到期结算由系统自动处理"),
        };
        ui.invoke_finish_edit();
        ui.set_dialog(format!("本地模拟 · {}", c.label).into());
        ui.set_details(format!("{} · {}\n{} · {} 张 × {}\n模拟成交价   {} {}\n1 USDT ≈ {} {}\n{terms}\n手续费   {}\n行情   {}\n到期   {}\n\n仅模拟现金结算，不向交易所发送订单。",
            q.venue.name(),q.symbol,q.desc(),r.trade.qty,q.face,c.price,q.venue.unit(),q.fx,q.venue.unit(),usd(c.fee),clock(q.at),clock(q.expiry)).into());
        ui.set_confirm_label("确认模拟交易".into());
        self.start_confirmation(ui, 30, false);
        self.prompt = Some(Prompt::Listed(Box::new(r)));
        Ok(())
    }
    pub(super) fn submit_listed(&mut self, ui: &MainWindow, review: Review) -> Result<()> {
        let short = matches!(review.trade.action, Action::Open { long: false, .. });
        let latest = self.listed_review(ui, short)?;
        // Continuous ticks can advance time without changing price or terms.
        let mut expected = review;
        expected.trade.quote.at = latest.trade.quote.at;
        if let (Some(old), Some(new)) = (&mut expected.holding, &latest.holding) {
            old.quote.at = new.quote.at;
        }
        ensure!(expected == latest, STALE);
        let review = latest;
        let mut b = self.book.clone();
        b.execute_listed(&review.trade, now())?;
        Store::check_book(&b)?;
        self.persist(b)?;
        self.listed.clear_selection(ui);
        self.listed.holdings = true;
        self.listed.note = format!(
            "{} · {} · 已模拟成交 {} 张",
            review.trade.quote.symbol, review.cost.label, review.trade.qty
        );
        self.listed.error = false;
        ui.set_listed_query("".into());
        self.list_contracts(ui);
        Ok(())
    }
    fn open_listed(&mut self, ui: &MainWindow) -> Result<()> {
        ensure!(
            self.session.is_none() && ui.get_mode() == 0 && !self.busy && !ui.get_listed_open(),
            LOCAL
        );
        self.listed.reset_data();
        self.listed.clear_selection(ui);
        let account = self.identity()?;
        if account != self.listed.account {
            self.listed.disconnect();
            self.listed.account = account.clone();
        }
        self.listed.owner = account;
        self.listed.market = Market::All;
        ui.set_flash("".into());
        ui.set_listed_open(true);
        Ok(())
    }
    pub(super) fn manage_listed(&mut self, ui: &MainWindow, id: u64) -> Result<()> {
        self.open_listed(ui)?;
        self.listed.holdings = true;
        self.listed_action(ui, "select", &id.to_string())
    }
    pub(super) fn listed_action(&mut self, ui: &MainWindow, op: &str, arg: &str) -> Result<()> {
        let result = self.handle_listed(ui, op, arg);
        if ui.get_listed_open() {
            if let Err(e) = &result {
                self.listed.warn(e)
            }
            if !matches!(op, "gear" | "all" | "cost" | "review") {
                self.list_contracts(ui)
            }
            self.render_listed(ui);
        }
        result
    }
    fn handle_listed(&mut self, ui: &MainWindow, op: &str, arg: &str) -> Result<()> {
        if op == "open" {
            self.open_listed(ui)?;
            self.request_listed(ui)?;
            return Ok(());
        }
        if op == "back" && self.listed.selected.is_none() && self.listed.reference.is_none() {
            self.close_listed(ui);
            return Ok(());
        }
        self.listed_access(ui)?;
        let p = &mut self.listed;
        match op {
            "back" => {
                p.clear_selection(ui);
                p.note.clear();
            }
            "tab" => {
                p.clear_selection(ui);
                p.note.clear();
                p.holdings = arg == "1";
                ui.set_listed_query("".into());
                if !p.holdings
                    && !p.loading
                    && p.quotes.is_empty()
                    && p.references.is_empty()
                    && p.market != Market::Massive
                {
                    self.request_listed(ui)?;
                }
            }
            "venue" | "product" => {
                if op == "venue" {
                    p.market = match arg {
                        "0" => Market::Crypto,
                        "1" => Market::Taiwan,
                        "2" => Market::Overseas,
                        "3" => Market::Massive,
                        "4" => Market::All,
                        "5" => Market::Index,
                        "6" => Market::Goods,
                        "7" => Market::Funds,
                        _ => bail!("未知市场"),
                    };
                } else {
                    p.product = match arg {
                        "0" => Product::Future,
                        "1" => Product::Call,
                        "2" => Product::Put,
                        _ => bail!("未知合约"),
                    };
                }
                p.clear_selection(ui);
                p.reset_data();
                ui.set_listed_symbol("".into());
                ui.set_listed_query("".into());
                if p.market != Market::Massive {
                    self.request_listed(ui)?;
                }
            }
            "broker" => {
                let input = p
                    .reference
                    .as_ref()
                    .and_then(|r| r.us_query.clone())
                    .context(STALE)?;
                p.clear_selection(ui);
                p.reset_data();
                p.market = Market::Massive;
                ui.set_listed_query("".into());
                ui.set_listed_symbol(input.into());
            }
            "next" if p.more => {
                let page = p.page + 1;
                self.load_page(ui, page)?;
            }
            "prev" if p.page > 1 => {
                let page = p.page - 1;
                self.load_page(ui, page)?;
            }
            "search" => self.request_listed(ui)?,
            "refresh" if p.selected.is_some() => {
                if p.selected
                    .as_ref()
                    .is_some_and(|q| matches!(q.venue, Venue::Massive | Venue::Cme))
                {
                    p.connect(ui)?;
                }
                p.stream = Default::default();
                p.settle_after = None;
                p.updated = None;
                p.note.clear();
            }
            "refresh" => self.request_listed(ui)?,
            "select" => {
                p.clear_selection(ui);
                p.note.clear();
                if p.holdings {
                    let id = arg.parse::<u64>()?;
                    let h = self
                        .book
                        .listed
                        .iter()
                        .find(|h| h.id == id)
                        .context(STALE)?;
                    if h.quote.product != p.product {
                        p.reset_data();
                    }
                    p.product = h.quote.product;
                    p.selected = Some(h.quote.clone());
                    p.id = Some(id);
                    p.gear = h.leverage;
                    ui.set_listed_qty(h.qty.to_string().into());
                } else if let Some(r) = p.references.iter().find(|r| r.key == arg) {
                    p.reference = Some(r.clone());
                } else {
                    p.selected = Some(
                        p.quotes
                            .iter()
                            .find(|q| q.key() == arg)
                            .context(FRESH)?
                            .clone(),
                    );
                }
            }
            "gear" => {
                let gear = arg.parse::<u32>()?;
                ensure!(
                    p.product == Product::Future
                        && !p.holdings
                        && matches!(gear, 1 | 5 | 10 | 20 | 50),
                    "杠杆无效"
                );
                p.gear = gear;
            }
            "all" => {
                ui.set_listed_qty(self.listed_holding().context(STALE)?.qty.to_string().into())
            }
            "review" => {
                ensure!(matches!(arg, "long" | "short"), "未知交易方向");
                self.review_listed(ui, arg == "short")?;
            }
            "filter" | "cost" => {}
            _ => bail!("未知操作"),
        }
        Ok(())
    }
    pub(super) fn listed_positions(&self, a: &mut Account) {
        for h in &self.book.listed {
            let q = &h.quote;
            a.positions.push(Item {
                id: format!("D:{}", h.id),
                market: q.key(),
                title: q.symbol.clone(),
                caption: format!("{} {}× · {} 张", h.side(), h.leverage, h.qty),
                detail: if q.expiry <= now() {
                    "待结算".into()
                } else {
                    format!("均价 {}", fmt(h.entry, 8))
                },
                value: fmt(h.pnl(), 6),
                gain: h.pnl() >= D::ZERO,
                position: Some(crate::session::PositionData {
                    spot: false,
                    quantity: D::from(h.qty),
                    entry: Some(h.entry),
                    liquidation: None,
                    mark: Some(q.price),
                    margin: Some(h.reserve()),
                    pnl: Some(h.pnl()),
                    ratio: h.pnl().checked_div(h.reserve()),
                }),
                ..Default::default()
            });
        }
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
pub(super) fn exercise(d: &mut Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::{ComponentHandle, LogicalSize, Model};
    let old = d.book.clone();
    let before = d.book.free();
    ui.set_mode(2);
    assert!(d.action(ui, "listed-open", "").is_err());
    ui.set_mode(0);
    d.open_listed(ui).unwrap();
    let t = now();
    let mut quotes = Vec::new();
    for (root, px, face) in [
        ("BTC", 48000, D::new(1, 3)),
        ("ETH", 1500, D::new(1, 2)),
        ("SOL", 100, D::ONE),
    ] {
        for i in 1..=4 {
            quotes.push(Quote {
                venue: Venue::Deribit,
                product: Product::Future,
                root: root.into(),
                symbol: format!(
                    "{root}_USDC-{}",
                    chrono::DateTime::from_timestamp(t + i as i64 * 604800, 0)
                        .unwrap()
                        .format("%-d%b%y")
                        .to_string()
                        .to_uppercase()
                ),
                price: D::from(px + i),
                face,
                strike: D::ZERO,
                expiry: t + i as i64 * 604800,
                at: t,
                fx: D::ONE,
            });
        }
    }
    let first = quotes[0].clone();
    let tag = d.listed.generation;
    d.listed.loading = true;
    d.listed.pending = vec![Market::Crypto, Market::Taiwan, Market::Goods, Market::Us];
    d.process(
        ui,
        Update::Listed(tag + 1, Market::Crypto, Ok(Batch::default())),
    )
    .unwrap();
    assert!(d.listed.loading);
    d.process(ui, Update::Listed(tag, Market::Crypto, Ok(quotes.into())))
        .unwrap();
    assert!(d.listed.loading);
    let tw = Quote {
        venue: Venue::Taifex,
        root: "TX".into(),
        symbol: "TX-2701".into(),
        fx: 32.into(),
        face: 200.into(),
        ..first.clone()
    };
    d.process(ui, Update::Listed(tag, Market::Taiwan, Ok(vec![tw].into())))
        .unwrap();
    let reference = Reference {
        key: "EM:113:au2702".into(),
        symbol: "au2702".into(),
        name: "沪金2702".into(),
        unit: "CNY",
        exchange: "上期所",
        at: t,
        price: D::new(76762, 2),
        underlying: String::new(),
        us_query: None,
    };
    d.process(
        ui,
        Update::Listed(
            tag,
            Market::Goods,
            Ok(Batch {
                references: vec![reference],
                ..Default::default()
            }),
        ),
    )
    .unwrap();
    d.process(
        ui,
        Update::Listed(tag, Market::Us, Err(anyhow::anyhow!("offline"))),
    )
    .unwrap();
    assert!(!d.listed.loading);
    assert_eq!(ui.get_listed_info().venue, Market::All as i32);
    assert_eq!(ui.get_listed_rows().row_count(), 14);
    assert!(ui
        .get_listed_rows()
        .row_data(0)
        .unwrap()
        .value
        .ends_with("TWD"));
    assert!(ui
        .get_listed_rows()
        .row_data(1)
        .unwrap()
        .value
        .ends_with("CNY"));
    assert!(ui.get_listed_info().note.contains("CME"));
    d.process(
        ui,
        Update::Listed(tag, Market::Us, Ok(vec![first.clone()].into())),
    )
    .unwrap();
    assert_eq!(ui.get_listed_rows().row_count(), 14);
    ui.window().set_size(LogicalSize::new(390., 844.));
    snap("ashare-global");
    d.action(ui, "listed-select", "EM:113:au2702").unwrap();
    assert!(ui.get_listed_info().indicative);
    assert!(d.action(ui, "listed-review", "long").is_err());
    snap("listed-reference");
    d.action(ui, "listed-back", "").unwrap();
    assert!(ui.get_listed_open());
    ui.set_listed_query("ETH".into());
    d.action(ui, "listed-filter", "").unwrap();
    assert_eq!(ui.get_listed_rows().row_count(), 4);
    ui.set_listed_query("".into());
    d.action(ui, "listed-select", &first.key()).unwrap();
    assert_eq!(ui.get_listed_info().currency, "USDC");
    assert!(d.action(ui, "listed-review", "long").is_err());
    d.listed.note.clear();
    d.listed.stream.inject(&first, true);
    d.action(ui, "listed-gear", "10").unwrap();
    ui.set_listed_qty("4".into());
    d.action(ui, "listed-cost", "").unwrap();
    assert!(ui.get_listed_info().can_submit);
    snap("ashare-global-order");
    for (w, h) in [
        (375., 812.),
        (393., 852.),
        (402., 874.),
        (414., 896.),
        (428., 926.),
        (430., 932.),
        (440., 956.),
    ] {
        ui.window().set_size(LogicalSize::new(w, h));
        snap("ashare-global-iphone");
    }
    ui.window().set_size(LogicalSize::new(760., 670.));
    snap("ashare-global-fold");
    ui.set_desktop(true);
    ui.window().set_size(LogicalSize::new(1320., 820.));
    snap("ashare-global-desktop");
    ui.set_desktop(false);
    ui.window().set_size(LogicalSize::new(390., 844.));
    d.action(ui, "listed-review", "short").unwrap();
    snap("ashare-global-confirm");
    ui.set_listed_qty("10".into());
    assert!(d.action(ui, "confirm", "").is_err());
    assert_eq!(d.book.free(), before);
    d.action(ui, "listed-review", "short").unwrap();
    ui.set_mode(3);
    assert!(d.action(ui, "confirm", "").is_err());
    ui.set_mode(0);
    d.action(ui, "listed-review", "short").unwrap();
    d.listed.stream.inject(&first, false);
    assert!(d.action(ui, "confirm", "").is_err());
    assert_eq!(d.book.free(), before);
    d.listed.stream.inject(&first, true);
    d.action(ui, "listed-review", "short").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert!(d.action(ui, "confirm", "").is_err());
    assert!(!d.book.listed[0].long);
    assert_eq!(d.book.listed[0].leverage, 10);
    assert_eq!(d.book.listed[0].qty, 10);
    let id = d.book.listed[0].id;
    assert!(d
        .local_account()
        .positions
        .iter()
        .any(|p| p.id == format!("D:{id}")));
    assert!(d.book.free() < before);
    snap("ashare-global-holdings");
    d.action(ui, "listed-select", &id.to_string()).unwrap();
    d.action(ui, "listed-review", "long").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert!(d.book.listed.is_empty());
    assert_eq!(d.book.free() + d.book.fees, before + old.fees);
    d.action(ui, "listed-venue", "3").unwrap();
    d.action(ui, "listed-product", "2").unwrap();
    d.action(ui, "listed-tab", "0").unwrap();
    ui.window().set_size(LogicalSize::new(320., 640.));
    ui.set_listed_symbol("SPY".into());
    snap("ashare-global-provider");
    let put = Quote {
        venue: Venue::Massive,
        product: Product::Put,
        symbol: format!(
            "O:SPY{}P00600000",
            chrono::DateTime::from_timestamp(first.expiry, 0)
                .unwrap()
                .format("%y%m%d")
        ),
        root: "SPY".into(),
        strike: 600.into(),
        price: D::new(245, 2),
        face: 100.into(),
        ..first
    };
    let key = put.key();
    d.listed.loading = true;
    d.listed.pending = vec![Market::Massive];
    d.process(
        ui,
        Update::Listed(d.listed.generation, Market::Massive, Ok(vec![put].into())),
    )
    .unwrap();
    d.action(ui, "listed-select", &key).unwrap();
    d.listed
        .stream
        .inject(d.listed.selected.as_ref().unwrap(), true);
    assert!(d.action(ui, "listed-gear", "10").is_err());
    assert!(d.action(ui, "listed-review", "short").is_err());
    d.listed.note.clear();
    d.action(ui, "listed-cost", "").unwrap();
    snap("ashare-global-put");
    d.action(ui, "listed-review", "long").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert_eq!(d.book.listed[0].reserve(), D::from(245));
    let p = &mut d.book.listed[0];
    p.quote.expiry = t - 10;
    p.quote.at = t - 60;
    let id = p.id;
    d.action(ui, "listed-back", "").unwrap();
    d.manage(ui, &format!("D:{id}"), true).unwrap();
    assert!(ui.get_listed_info().expired);
    assert!(d.action(ui, "listed-review", "long").is_err());
    snap("ashare-global-settle");
    let h = d.book.listed[0].clone();
    let owner = std::mem::replace(&mut d.listed.account, "different".into());
    assert!(d
        .apply_settlements(ui, vec![(h.clone(), Ok(590.into()))])
        .is_err());
    d.listed.account = owner;
    assert!(!d
        .apply_settlements(ui, vec![(h.clone(), Err(anyhow::anyhow!("未公布")))])
        .unwrap());
    let mut changed = h.clone();
    changed.qty += 1;
    d.apply_settlements(ui, vec![(changed, Ok(590.into()))])
        .unwrap();
    assert_eq!(d.book.listed.len(), 1);
    d.close_listed(ui);
    let (tx, rx) = mpsc::channel();
    d.listed.settlement = Some(rx);
    tx.send(vec![(h.clone(), Ok(590.into()))]).unwrap();
    d.listed.updated = None;
    d.pump_listed(ui);
    assert!(d.book.listed.is_empty());
    d.apply_settlements(ui, vec![(h, Ok(590.into()))]).unwrap();
    d.open_listed(ui).unwrap();
    assert!(d.book.listed.is_empty());
    assert_eq!(d.book.realized - old.realized, D::from(755));
    ui.set_listed_key("TEST-ONLY".into());
    d.suspend_ui(ui);
    assert!(ui.get_listed_key().is_empty() && !ui.get_listed_open());
    d.book = old;
    d.store.set("book", &d.book).unwrap();
    ui.window().set_size(LogicalSize::new(390., 844.));
    ui.set_flash("".into());
}
