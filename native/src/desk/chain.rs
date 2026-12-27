use super::{model, MainWindow, Row, Store};
use crate::{
    book::now,
    chain::{
        self,
        swap::{self, Intent, Quote},
        wallet::{Reply, Wallet},
        Market, Token, USDC,
    },
    time_label, ChainInfo, ChainRow,
};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

type Job<T> = Option<Receiver<Result<T>>>;
fn job<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Job<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    Some(rx)
}
fn poll<T>(slot: &mut Job<T>) -> Option<Result<T>> {
    let r = match slot.as_ref()?.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return None,
        Err(_) => Err(anyhow::anyhow!("链上服务暂时不可用，请检查网络")),
    };
    *slot = None;
    Some(r)
}
fn short(s: &str) -> String {
    if s.len() > 14 && s.is_ascii() {
        format!("{}…{}", &s[..6], &s[s.len() - 5..])
    } else {
        s.to_owned()
    }
}
fn money(v: Option<f64>) -> String {
    match v {
        Some(n) if n >= 1e9 => format!("${:.2}B", n / 1e9),
        Some(n) if n >= 1e6 => format!("${:.2}M", n / 1e6),
        Some(n) if n >= 1e3 => format!("${:.2}K", n / 1e3),
        Some(n) => format!("${n:.2}"),
        None => "—".into(),
    }
}
fn row(t: &Token, icons: &std::collections::HashMap<String, slint::Image>) -> ChainRow {
    let price = if t.price >= 100. {
        format!("${:.2}", t.price)
    } else if t.price < 1e-7 {
        format!("${:.3e}", t.price)
    } else {
        format!("${:.*}", (4. - t.price.log10().floor()) as usize, t.price)
    };
    ChainRow {
        icon: icons.get(&t.mint).cloned().unwrap_or_default(),
        mint: t.mint.as_str().into(),
        symbol: t.symbol.as_str().into(),
        mark: t
            .symbol
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase()
            .to_string()
            .into(),
        cap: money(t.cap).into(),
        price: price.into(),
        change: t
            .change
            .map_or_else(|| "—".into(), |n| format!("{n:+.2}%"))
            .into(),
        tone: i32::from(t.mint.as_bytes()[0] % 6),
        up: t.change.is_some_and(|v| v >= 0.),
        stock: t.stock,
        boost: t.boost,
        suspect: t.suspect,
        verified: t.verified,
        liquidity: money(t.liquidity).into(),
    }
}
#[derive(Serialize, Deserialize, Clone)]
struct Receipt {
    signature: String,
    time: i64,
    paid: String,
    minimum: String,
    mint: String,
    confirmed: Option<bool>,
}
impl Receipt {
    fn row(&self) -> Row {
        Row {
            key: self.signature.as_str().into(),
            name: format!("{} → ≥ {}", self.paid, self.minimum).into(),
            meta: format!("{}  ·  {}", time_label(self.time), short(&self.mint)).into(),
            flag: self.confirmed == Some(false),
            up: self.confirmed == Some(true),
            value: match self.confirmed {
                None => "待核实",
                Some(true) => "链上已确认",
                Some(false) => "链上失败",
            }
            .into(),
            ..Default::default()
        }
    }
}
enum Load {
    List(Market),
    Quote(Box<Quote>),
}
#[derive(Default)]
pub(super) struct Panel {
    icons: std::collections::HashMap<String, slint::Image>,
    images: Option<Receiver<(String, Vec<u8>)>>,
    info: ChainInfo,
    items: Vec<Token>,
    selected: Option<Token>,
    owner: String,
    wallet: Wallet,
    quote: Option<Quote>,
    load: Job<Load>,
    scale: Job<rust_decimal::Decimal>,
    balance: Job<u64>,
    available: Option<u64>,
    receipts: Vec<Receipt>,
    status: Job<(String, Option<bool>)>,
    last_refresh: Option<Instant>,
}
const RECORDS: &str = "chain-receipts";
impl Panel {
    pub(super) fn init(store: &Store) -> Self {
        Self {
            receipts: store.get(RECORDS).ok().flatten().unwrap_or_default(),
            ..Default::default()
        }
    }
    fn render(&self, ui: &MainWindow) {
        let mut state = self.info.clone();
        state.waiting = self.wallet.waiting();
        state.loading = self.load.is_some();
        state.sending = self.status.is_some();
        state.wallet = short(&self.owner).into();
        if let Some(t) = &self.selected {
            state.selected = row(t, &self.icons);
            state.ready = t.scale.is_some();
            if self.scale.is_some() {
                state.note = "正在核对合约与精度…".into();
            }
            if !state.ready && self.scale.is_none() && !t.suspect && state.note.is_empty() {
                state.error = true;
                state.note = "无法核对代币换算比例，请刷新".into();
            }
            state.pay_unit = if state.sell {
                t.symbol.as_str()
            } else {
                "USDC"
            }
            .into();
            state.balance = self
                .available
                .map_or_else(
                    || "—".into(),
                    |n| format!("{} {}", swap::display(t, n, !state.sell), state.pay_unit),
                )
                .into();
            if let Some(q) = &self.quote {
                let unit = if state.sell { "USDC" } else { &t.symbol };
                state.seconds = q.seconds() as i32;
                state.receive =
                    format!("{} {unit}", swap::display(t, q.receive, state.sell)).into();
                state.minimum =
                    format!("{} {unit}", swap::display(t, q.minimum, state.sell)).into();
                state.impact = q
                    .impact
                    .map_or_else(|| "—".to_owned(), |n| format!("{:.3}%", n.abs()))
                    .into();
                state.fee = q
                    .sol_debit
                    .map_or_else(
                        || "—".to_owned(),
                        |n| format!("≈ {} SOL", swap::amount(n, 9)),
                    )
                    .into();
            }
        }
        ui.set_chain_info(state);
    }
    fn rows(&self, ui: &MainWindow) {
        ui.set_chain_rows(model(
            self.items
                .iter()
                .filter(|t| match self.info.tab {
                    1 => t.stock,
                    2 => t.boost,
                    _ => true,
                })
                .map(|t| row(t, &self.icons))
                .collect(),
        ));
        ui.set_chain_receipts(model(self.receipts.iter().map(Receipt::row).collect()));
    }
    fn note(&mut self, s: &str, error: bool) {
        self.info.note = s.into();
        self.info.error = error;
    }
    fn invalidate(&mut self) {
        self.quote = None;
        self.load = None;
        self.wallet.cancel();
        self.info.quoted = "".into();
        self.note("", false);
    }
    fn clear_selection(&mut self, ui: &MainWindow) {
        self.invalidate();
        self.scale = None;
        self.selected = None;
        self.info.sell = false;
        self.balance = None;
        self.available = None;
        ui.set_chain_amount("".into());
    }
    fn fetch(&mut self, ui: &MainWindow, q: String) -> Result<()> {
        ensure!(
            self.last_refresh
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(2)),
            "请求过快，请稍后再试"
        );
        self.clear_selection(ui);
        self.info.listed = q.as_str().into();
        self.items.clear();
        self.images = None;
        self.icons.clear();
        self.rows(ui);
        self.note("正在获取链上行情…", false);
        if !cfg!(test) {
            self.last_refresh = Some(Instant::now());
            self.load = job(move || Market::fetch(&q).map(Load::List));
        }
        Ok(())
    }
    fn load_balance(&mut self) {
        self.balance = None;
        self.available = None;
        if self.owner.is_empty() || cfg!(test) {
            return;
        }
        let Some(t) = &self.selected else { return };
        let owner = self.owner.clone();
        let mint = if self.info.sell {
            t.mint.clone()
        } else {
            USDC.to_owned()
        };
        self.balance = job(move || chain::balance(&owner, &mint));
    }
    fn intent(&self, ui: &MainWindow) -> Result<Intent> {
        Intent::new(
            self.selected.as_ref().context("请先选择代币")?,
            self.info.sell,
            &ui.get_chain_amount(),
            &self.owner,
        )
    }
    fn act(&mut self, ui: &MainWindow, op: &str, arg: &str) -> Result<()> {
        if op == "open" && !ui.get_chain_open() {
            ui.set_chain_open(true);
            self.info = Default::default();
            ui.set_chain_query("".into());
            return self.fetch(ui, String::new());
        }
        ensure!(ui.get_chain_open(), "请先打开链上页面");
        match op {
            "back" => {
                if self.info.history {
                    self.info.history = false;
                    self.note("", false);
                    if self.items.is_empty() {
                        self.last_refresh = None;
                        self.fetch(ui, self.info.listed.to_string())?;
                    }
                } else if self.selected.is_some() {
                    self.clear_selection(ui)
                } else {
                    self.clear_selection(ui);
                    self.wallet = Default::default();
                    self.owner.clear();
                    self.images = None;
                    self.icons.clear();
                    self.items.clear();
                    self.rows(ui);
                    self.last_refresh = None;
                    ui.set_chain_open(false);
                }
            }
            "cancel" => self.invalidate(),
            "tab" => {
                self.info.tab = arg.parse::<i32>()?.clamp(0, 2);
                if self.selected.is_some() {
                    self.clear_selection(ui);
                }
                if !self.info.listed.is_empty() {
                    ui.set_chain_query("".into());
                    self.fetch(ui, String::new())?
                }
                self.rows(ui);
            }
            "search" | "refresh" => {
                let mut query = ui.get_chain_query().trim().to_string();
                if op == "search" && query == self.info.listed.as_str() {
                    query.clear();
                    ui.set_chain_query("".into());
                }
                if !query.is_empty() {
                    self.info.tab = 0;
                }
                self.fetch(ui, query)?;
            }
            "select" => {
                let t = self
                    .items
                    .iter()
                    .find(|t| t.mint == arg)
                    .context("代币行情已变化")?
                    .clone();
                self.clear_selection(ui);
                if !cfg!(test) && !t.suspect {
                    let pending = t.clone();
                    self.scale = job(move || swap::mint_scale(&pending));
                }
                self.selected = Some(t);
                self.load_balance();
            }
            "side" => {
                if self.info.sell != (arg == "1") {
                    self.invalidate();
                    self.info.sell = arg == "1";
                    ui.set_chain_amount("".into());
                    self.load_balance();
                }
            }
            "history" => {
                self.clear_selection(ui);
                self.info.history = true;
                if self.status.is_none() {
                    if let Some(r) = self.receipts.iter().find(|r| r.confirmed.is_none()) {
                        self.follow(r.signature.clone(), None);
                        self.note("正在核对链上回执…", false);
                    }
                }
                self.rows(ui);
            }
            "receipt" => {
                ensure!(
                    self.receipts.iter().any(|r| r.signature == arg)
                        && arg.len() <= 88
                        && bs58::decode(arg).into_vec().is_ok_and(|v| v.len() == 64),
                    "回执无效"
                );
                crate::news::open_link(&format!("https://explorer.solana.com/tx/{arg}"))?;
            }
            "explorer" => {
                let mint = &self.selected.as_ref().context("请先选择代币")?.mint;
                crate::news::open_link(&format!("https://explorer.solana.com/address/{mint}"))?;
            }
            "wallet" => {
                self.invalidate();
                if self.owner.is_empty() {
                    self.wallet.start("", &[])?;
                    self.note(
                        if cfg!(any(target_os = "ios", target_os = "android")) {
                            "请在 Phantom 中确认连接"
                        } else {
                            "请在浏览器中选择钱包"
                        },
                        false,
                    )
                } else {
                    self.owner.clear();
                    self.wallet = Default::default();
                    self.load_balance();
                }
            }
            "quote" => {
                ensure!(
                    self.load.is_none() && self.status.is_none() && !self.wallet.waiting(),
                    "请等待上一笔请求完成"
                );
                self.invalidate();
                let i = self.intent(ui)?;
                let t = self.selected.clone().context("请先选择代币")?;
                if self.available.is_some_and(|n| n < i.pay) {
                    self.load_balance();
                    bail!("余额不足，已重新查询余额")
                }
                self.info.quoted = ui.get_chain_amount();
                self.note(
                    if self.owner.is_empty() {
                        "正在试算兑换…"
                    } else {
                        "正在核对合约与模拟主网交易…"
                    },
                    false,
                );
                self.load = job(move || swap::quote(&t, i).map(Box::new).map(Load::Quote));
            }
            "sign" => {
                let intent = self.intent(ui)?;
                let q = self.quote.as_ref().context("请重新报价")?;
                ensure!(
                    !self.owner.is_empty()
                        && self.status.is_none()
                        && !q.tx.is_empty()
                        && intent == q.intent
                        && q.seconds() > 3
                        && ui.get_chain_amount() == self.info.quoted,
                    "输入已变化或报价已过期，请重新报价"
                );
                self.wallet.start(&self.owner, &q.tx)?;
                self.note("请在钱包核对并签名，签名后将提交交易", false);
            }
            _ => bail!("未知链上操作"),
        }
        Ok(())
    }
    pub(super) fn action(&mut self, ui: &MainWindow, op: &str, arg: &str) {
        if let Err(e) = self.act(ui, op, arg) {
            self.note(&e.to_string(), true);
        }
        self.render(ui);
    }
    fn follow(&mut self, id: String, signed: Option<swap::Signed>) {
        self.status = job(move || {
            if let Some(s) = signed {
                // A timeout may follow a successful broadcast. Poll by the locally verified signature only.
                if matches!(s.submit(), Ok(false)) {
                    return Ok((id, Some(false)));
                }
                for _ in 0..12 {
                    std::thread::sleep(Duration::from_secs(2));
                    if let Ok(Some(ok)) = swap::confirmed(&id) {
                        return Ok((id, Some(ok)));
                    }
                }
                Ok((id, None))
            } else {
                Ok((id.clone(), swap::confirmed(&id)?))
            }
        });
    }
    fn receive(&mut self, ui: &MainWindow, store: &Store, r: Reply) -> Result<()> {
        match r {
            Reply::Connected(owner) => {
                self.invalidate();
                self.owner = owner;
                self.load_balance();
                self.note("钱包已连接，请重新获取交易报价", false);
            }
            Reply::Signed(bytes) => {
                let intent = self.intent(ui)?;
                let quote = self.quote.take().context("请重新报价")?;
                ensure!(
                    self.status.is_none()
                        && quote.intent == intent
                        && ui.get_chain_amount() == self.info.quoted,
                    "输入已变化或报价已过期，请重新报价"
                );
                let tx = quote.verify(bytes)?;
                let token = self.selected.as_ref().context("请先选择代币")?;
                let (pay, receive) = if self.info.sell {
                    (token.symbol.as_str(), "USDC")
                } else {
                    ("USDC", token.symbol.as_str())
                };
                let r = Receipt {
                    signature: tx.signature.clone(),
                    time: now(),
                    mint: token.mint.clone(),
                    paid: format!(
                        "{} {pay}",
                        swap::display(token, intent.pay, !self.info.sell)
                    ),
                    minimum: format!(
                        "{} {receive}",
                        swap::display(token, quote.minimum, self.info.sell)
                    ),
                    confirmed: None,
                };
                ensure!(
                    !self.receipts.iter().any(|old| old.signature == r.signature),
                    "此签名已经提交"
                );
                let mut records = self.receipts.clone();
                records.insert(0, r);
                records.truncate(100);
                store
                    .set(RECORDS, &records)
                    .context("无法保存回执，未提交")?;
                self.receipts = records;
                self.follow(tx.signature.clone(), Some(tx));
                ui.set_chain_amount("".into());
                self.rows(ui);
                self.note("已签名，正在提交并核对回执", false);
            }
        }
        Ok(())
    }
    pub(super) fn pump(&mut self, ui: &MainWindow, store: &Store) {
        let mut dirty = false;
        if let Some(result) = poll(&mut self.status) {
            dirty = true;
            match result {
                Ok((id, Some(ok))) => {
                    if let Some(r) = self.receipts.iter_mut().find(|r| r.signature == id) {
                        r.confirmed = Some(ok);
                    }
                    self.note(
                        if ok {
                            "链上已确认，请查看记录"
                        } else {
                            "交易链上失败，请查看记录"
                        },
                        !ok,
                    );
                    if store.set(RECORDS, &self.receipts).is_err() {
                        self.note("回执保存失败，请在浏览器核实", true);
                    }
                    self.load_balance();
                    self.rows(ui);
                }
                _ => self.note("结果待核实，请查记录，勿重复下单", true),
            }
        }
        if !ui.get_chain_open() {
            return;
        }
        if let Some(images) = &self.images {
            let mut changed = false;
            for (mint, rgba) in images.try_iter() {
                if rgba.len() != 64 * 64 * 4 {
                    continue;
                }
                let pixels =
                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, 64, 64);
                self.icons.insert(mint, slint::Image::from_rgba8(pixels));
                changed = true;
            }
            if changed {
                self.rows(ui);
                dirty = true;
            }
        }
        if let Some(scale) = poll(&mut self.scale) {
            if let Some(t) = &mut self.selected {
                match scale {
                    Ok(s) => t.scale = Some(s),
                    Err(e) => self.note(&e.to_string(), true),
                }
                dirty = true;
            }
        }
        if let Some(balance) = poll(&mut self.balance) {
            self.available = balance.ok();
            dirty = true;
        }
        if let Some(r) = poll(&mut self.load) {
            dirty = true;
            match r {
                Ok(Load::List(market)) => {
                    self.items = market.items;
                    self.images = Some(chain::icons(&self.items));
                    self.rows(ui);
                    self.note(
                        if market.partial {
                            "部分行情暂不可用，可稍后刷新"
                        } else {
                            ""
                        },
                        market.partial,
                    );
                }
                Ok(Load::Quote(q))
                    if self.intent(ui).is_ok_and(|i| i == q.intent)
                        && ui.get_chain_amount() == self.info.quoted =>
                {
                    self.note(
                        if q.tx.is_empty() {
                            "仅供试算，连接钱包后重新报价"
                        } else {
                            "主网预检通过，请核对钱包交易"
                        },
                        false,
                    );
                    self.quote = Some(*q);
                }
                Ok(_) => self.invalidate(),
                Err(e) => self.note(&e.to_string(), true),
            }
        }
        if let Some(q) = &self.quote {
            let seconds = q.seconds();
            dirty |= seconds as i32 != ui.get_chain_info().seconds;
            if seconds == 0 || self.info.quoted != ui.get_chain_amount() {
                self.invalidate();
                dirty = true;
                if seconds == 0 {
                    self.note("报价已过期，请重新报价", true);
                }
            }
        }
        if let Some(result) = self.wallet.poll() {
            dirty = true;
            if let Err(e) = result.and_then(|reply| self.receive(ui, store, reply)) {
                self.invalidate();
                self.note(&e.to_string(), true);
            }
        }
        if dirty {
            self.render(ui);
        }
    }
}

#[cfg(test)]
pub(super) fn exercise(desk: &mut super::Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::{ComponentHandle, LogicalSize, Model};
    let start = ui.get_page();
    ui.set_page(0);
    desk.action(ui, "chain-open", "").unwrap();
    assert!(ui.get_chain_open());
    let p = &mut desk.chain;
    p.note("", false);
    p.items = crate::chain::samples();
    p.rows(ui);
    p.render(ui);
    ui.set_light(true);
    ui.set_desktop(false);
    for (w, h) in [(390., 844.), (320., 568.), (466., 678.), (951., 669.)] {
        ui.window().set_size(LogicalSize::new(w, h));
        snap("chain-list");
    }
    p.act(ui, "tab", "2").unwrap();
    assert_eq!(ui.get_chain_rows().row_count(), 1);
    p.act(ui, "tab", "1").unwrap();
    assert_eq!(ui.get_chain_rows().row_count(), 6);
    let mint = ui.get_chain_rows().row_data(0).unwrap().mint;
    p.act(ui, "select", &mint).unwrap();
    ui.set_chain_amount("10".into());
    p.info.quoted = ui.get_chain_amount();
    p.owner = crate::chain::SOL.to_string();
    p.available = Some(1570000000);
    p.quote = Some(Quote {
        intent: p.intent(ui).unwrap(),
        receive: 2876904,
        minimum: 2862520,
        impact: Some(0.07),
        tx: vec![],
        sol_debit: Some(2070000),
        at: Instant::now(),
    });
    p.render(ui);
    for (w, h) in [(320., 568.), (390., 844.), (951., 669.), (1366., 768.)] {
        ui.set_desktop(w > 1000.);
        ui.set_light(w < 900.);
        ui.window().set_size(LogicalSize::new(w, h));
        snap("chain-order");
    }
    ui.set_chain_amount("11".into());
    assert!(p.act(ui, "sign", "").is_err());
    p.pump(ui, &desk.store);
    assert!(p.quote.is_none());
    p.act(ui, "side", "1").unwrap();
    assert!(ui.get_chain_amount().is_empty());
    p.act(ui, "back", "").unwrap();
    assert!(p.selected.is_none());
    p.act(ui, "back", "").unwrap();
    assert!(!ui.get_chain_open() && p.owner.is_empty());
    ui.set_page(start);
}
