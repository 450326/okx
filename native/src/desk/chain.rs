mod local;
use super::{model, MainWindow, Row, Store};
use crate::chain::vault::Vault;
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

pub(super) type Job<T> = Option<Receiver<Result<T>>>;
pub(super) fn job<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Job<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    Some(rx)
}
pub(super) fn poll<T>(slot: &mut Job<T>) -> Option<Result<T>> {
    let r = match slot.as_ref()?.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return None,
        Err(_) => Err(anyhow::anyhow!("链上服务暂时不可用，请检查网络")),
    };
    *slot = None;
    Some(r)
}
pub(super) fn short(s: &str) -> String {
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
    external: String,
    vault: Option<Vault>,
    vault_bad: bool,
    unlock: Job<local::Response>,
    quote: Option<Quote>,
    load: Job<Load>,
    scale: Job<rust_decimal::Decimal>,
    balance: Job<u64>,
    available: Option<u64>,
    receipts: Vec<Receipt>,
    status: Job<(String, Option<bool>)>,
    last_refresh: Option<Instant>,
    pub(super) settled: bool,
}
const RECORDS: &str = "chain-receipts";
impl Panel {
    pub(super) fn init(store: &Store) -> Self {
        let vault = Vault::load(store);
        Self {
            vault_bad: vault.is_err(),
            vault: vault.ok().flatten(),
            receipts: store.get(RECORDS).ok().flatten().unwrap_or_default(),
            ..Default::default()
        }
    }
    fn render(&self, ui: &MainWindow) {
        let mut state = self.info.clone();
        state.vault_bad = self.vault_bad;
        state.external = self.external.as_str().into();
        state.local_owner = self.local_owner().into();
        state.exchange_pair = self
            .selected
            .as_ref()
            .and_then(Token::exchange_pair)
            .unwrap_or_default()
            .into();
        state.waiting = self.wallet.waiting();
        state.loading = self.load.is_some();
        state.sending = self.status.is_some();
        state.wallet = short(&self.owner).into();
        if let Some(t) = &self.selected {
            state.selected = row(t, &self.icons);
            state.ready = t.scale.is_some();
            if state.venue != 2 && self.scale.is_some() {
                state.note = "正在核对合约与精度…".into();
            }
            if state.venue != 2
                && !state.ready
                && self.scale.is_none()
                && !t.suspect
                && state.note.is_empty()
            {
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
    pub(super) fn close(&mut self, ui: &MainWindow) {
        self.clear_selection(ui);
        self.owner.clear();
        self.images = None;
        self.icons.clear();
        self.items.clear();
        self.rows(ui);
        self.last_refresh = None;
        ui.set_chain_open(false);
        self.render(ui);
    }
    pub(super) fn pair(&self) -> Option<String> {
        if self.info.venue == 2 {
            self.selected.as_ref()?.exchange_pair()
        } else {
            None
        }
    }
    pub(super) fn warn(&mut self, ui: &MainWindow, message: &str) {
        self.note(message, true);
        self.render(ui);
    }
    fn act(&mut self, ui: &MainWindow, op: &str, arg: &str) -> Result<()> {
        if op == "open" && !ui.get_chain_open() {
            ui.set_chain_open(true);
            self.info = Default::default();
            self.owner = self.external.clone();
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
                    self.close(ui);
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
            "venue" => {
                let venue = arg.parse::<i32>()?;
                ensure!(
                    (0..=2).contains(&venue) && self.selected.is_some(),
                    "请先选择代币"
                );
                if self.info.venue != venue {
                    self.invalidate();
                    self.info.venue = venue;
                    self.owner = match venue {
                        0 => self.external.clone(),
                        1 => self.local_owner(),
                        _ => String::new(),
                    };
                    ui.set_chain_amount("".into());
                    self.load_balance();
                }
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
                if self.info.venue == 1 {
                    self.sheet(ui, 1);
                    return Ok(());
                }
                ensure!(self.info.venue == 0, "请切换到外部钱包");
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
                    self.external.clear();
                    self.wallet = Default::default();
                    self.load_balance();
                }
            }
            "quote" => {
                ensure!(self.info.venue != 2, "请使用 OKX 现货下单");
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
                if self.info.venue == 1 {
                    ensure!(self.owner == self.local_owner(), "请核对钱包地址");
                    self.sheet(ui, 6);
                    return Ok(());
                }
                ensure!(
                    self.info.venue == 0 && self.external == self.owner,
                    "请核对钱包地址"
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
                ensure!(
                    !ui.get_chain_open() || self.info.venue == 0,
                    "请切换到外部钱包"
                );
                self.external = owner.clone();
                if ui.get_chain_open() {
                    self.owner = owner;
                }
                self.load_balance();
                self.note("钱包已连接，请重新获取交易报价", false);
            }
            Reply::Signed(bytes) => {
                ensure!(ui.get_chain_open(), "请重新报价");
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
        let mut dirty = self.pump_local(ui, store);
        if let Some(result) = poll(&mut self.status) {
            dirty = true;
            match result {
                Ok((id, Some(ok))) => {
                    self.settled = true;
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
            if let Some(result) = self.wallet.poll() {
                let error = result.and_then(|r| self.receive(ui, store, r)).err();
                ui.set_funds_message(error.map(|e| e.to_string()).unwrap_or_default().into());
                dirty = true;
            }
            if dirty {
                self.render(ui);
            }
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
                if ui.get_wallet_page() == 6 {
                    self.sheet(ui, 0);
                }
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
    p.action(ui, "venue", "2");
    assert!(p.pair().is_some());
    assert!(p.act(ui, "quote", "").is_err());
    assert!(p.act(ui, "sign", "").is_err());
    snap("chain-exchange");
    p.action(ui, "venue", "1");
    assert!(p.pair().is_none());
    p.action(ui, "wallet", "");
    p.wallet_action(ui, "create");
    assert_eq!(ui.get_wallet_page(), 2);
    ui.set_wallet_pass("wrong".into());
    ui.set_wallet_repeat("retry".into());
    p.wallet_action(ui, "submit");
    assert!(
        ui.get_wallet_pass().is_empty()
            && ui.get_wallet_repeat().is_empty()
            && !ui.get_wallet_note().is_empty()
    );
    p.wallet_action(ui, "back");
    p.wallet_action(ui, "restore");
    ui.set_wallet_code("offline".into());
    p.wallet_action(ui, "back");
    assert!(ui.get_wallet_code().is_empty());
    p.wallet_action(ui, "back");
    assert_eq!(ui.get_wallet_page(), 0);
    p.vault = Some(Vault::create("headless preview only").unwrap());
    p.action(ui, "venue", "0");
    p.action(ui, "venue", "1");
    assert_eq!(p.owner, p.local_owner());
    p.action(ui, "wallet", "");
    ui.set_desktop(false);
    ui.window().set_size(LogicalSize::new(390., 844.));
    snap("wallet-manager");
    p.wallet_action(ui, "backup");
    assert_eq!(ui.get_wallet_page(), 4);
    ui.set_wallet_pass("headless preview only".into());
    p.wallet_action(ui, "submit");
    assert!(ui.get_wallet_pass().is_empty() && ui.get_wallet_busy());
    p.wallet_action(ui, "back");
    assert!(p.unlock.is_none() && !ui.get_wallet_busy() && ui.get_wallet_code().is_empty());
    p.wallet_action(ui, "back");
    ui.set_chain_amount("25.00".into());
    p.info.quoted = ui.get_chain_amount();
    p.quote = Some(Quote {
        intent: p.intent(ui).unwrap(),
        receive: 120000000,
        minimum: 119400000,
        impact: Some(0.05),
        tx: vec![1; 66],
        sol_debit: Some(10000),
        at: Instant::now(),
    });
    p.action(ui, "sign", "");
    assert_eq!(ui.get_wallet_page(), 6);
    snap("wallet-approve");
    ui.set_wallet_pass("cancel".into());
    p.wallet_action(ui, "back");
    assert!(ui.get_wallet_pass().is_empty() && p.status.is_none());
    p.action(ui, "sign", "");
    p.quote.as_mut().unwrap().at -= Duration::from_secs(300);
    p.pump(ui, &desk.store);
    assert_eq!(ui.get_wallet_page(), 0);
    assert!(p.status.is_none());
    p.action(ui, "venue", "2");
    assert!(ui.get_chain_amount().is_empty());
    assert!(p.owner.is_empty());
    snap("chain-exchange");
    p.act(ui, "back", "").unwrap();
    assert!(p.selected.is_none());
    p.act(ui, "back", "").unwrap();
    assert!(!ui.get_chain_open() && p.owner.is_empty());
    p.external = crate::chain::SOL.into();
    p.render(ui);
    ui.set_page(3);
    desk.render(ui);
    desk.action(ui, "funds-open", "").unwrap();
    desk.funds.example(ui);
    for (w, h) in [(320., 568.), (390., 844.), (951., 669.), (1366., 768.)] {
        ui.set_desktop(w > 1000.);
        ui.set_light(w < 900.);
        ui.window().set_size(LogicalSize::new(w, h));
        snap("funds");
        ui.set_funds_open(false);
        snap("assets");
        ui.set_funds_open(true);
    }
    desk.action(ui, "watch-open", "").unwrap();
    desk.action(ui, "watch-add", "").unwrap();
    ui.set_desktop(false);
    ui.set_light(true);
    ui.window().set_size(LogicalSize::new(390., 844.));
    snap("network-list");
    assert_eq!(
        ui.get_watch_rows().row_count(),
        crate::chain::networks::NETWORKS.len()
    );
    desk.action(ui, "watch-choose", "eth").unwrap();
    assert_eq!(ui.get_watch_page(), 3);
    ui.set_watch_address("not an address".into());
    desk.action(ui, "watch-save", "").unwrap();
    assert_eq!(ui.get_watch_page(), 3);
    assert!(desk.addresses.entries().is_empty());
    snap("network-add");
    let address = "0xde709f2102306220921060314715629080e2fb77";
    ui.set_watch_address(address.into());
    desk.action(ui, "watch-save", "").unwrap();
    assert!(ui.get_watch_page() == 4 && ui.get_watch_can_open());
    assert_eq!(
        super::addresses::Panel::init(&desk.store).entries().len(),
        1
    );
    snap("network-receive");
    ui.window().set_size(LogicalSize::new(320., 568.));
    snap("network-receive");
    desk.action(ui, "watch-back", "").unwrap();
    desk.action(ui, "watch-add", "").unwrap();
    desk.action(ui, "watch-choose", "eth").unwrap();
    ui.set_watch_address(address.into());
    desk.action(ui, "watch-save", "").unwrap();
    assert!(ui.get_watch_page() == 3 && !ui.get_watch_note().is_empty());
    desk.action(ui, "watch-back", "").unwrap();
    desk.action(ui, "watch-choose", "bsc").unwrap();
    ui.set_watch_address(address.into());
    desk.action(ui, "watch-save", "").unwrap();
    assert_eq!(desk.addresses.entries().len(), 2);
    desk.action(ui, "watch-back", "").unwrap();
    snap("network-view");
    for count in [1, 0] {
        desk.action(ui, "watch-view", "0").unwrap();
        desk.action(ui, "watch-remove", "").unwrap();
        assert_eq!(desk.addresses.entries().len(), count + 1);
        desk.action(ui, "watch-confirm", "").unwrap();
        assert_eq!(desk.addresses.entries().len(), count);
    }
    assert!(!ui.get_show_test() && !ui.get_home_all());
    desk.action(ui, "watch-environment", "test").unwrap();
    assert!(ui.get_watch_test());
    desk.action(ui, "watch-add", "").unwrap();
    assert_eq!(
        ui.get_watch_rows().row_count(),
        crate::chain::networks::TESTNETS.len()
    );
    snap("testnet-list");
    desk.action(ui, "watch-choose", "eth").unwrap();
    assert!(ui.get_watch_page() == 2 && !ui.get_watch_note().is_empty());
    desk.action(ui, "watch-choose", "sepolia").unwrap();
    ui.set_watch_address(address.into());
    ui.set_watch_contract("0x0000000000000000000000000000000000001234".into());
    ui.global::<crate::Editing>()
        .invoke_number("watch-price".into(), "".into());
    for k in ["2", ".", "5", "done"] {
        ui.invoke_pad_key(k.into());
    }
    assert_eq!(ui.get_watch_price(), "2.5");
    snap("testnet-add");
    desk.action(ui, "watch-save", "").unwrap();
    assert_eq!(ui.get_watch_page(), 4);
    assert!(ui.get_watch_can_open() && ui.get_watch_test());
    snap("testnet-receive");
    ui.set_watch_price("0".into());
    desk.action(ui, "watch-set-price", "").unwrap();
    assert!(!ui.get_watch_note().is_empty());
    ui.set_watch_price("0.25".into());
    desk.action(ui, "watch-set-price", "").unwrap();
    let loaded = super::addresses::Panel::init(&desk.store);
    assert!(loaded.visible(false).is_empty());
    assert_eq!(
        loaded.visible(true)[0].test_price,
        Some(super::D::new(25, 2))
    );
    desk.action(ui, "watch-back", "").unwrap();
    desk.action(ui, "watch-back", "").unwrap();
    desk.action(ui, "funds-back", "").unwrap();
    let available = ui.get_available();
    let equity = desk.book.equity();
    desk.action(ui, "page", "4").unwrap();
    desk.action(ui, "show-test", "").unwrap();
    desk.action(ui, "home-all", "").unwrap();
    assert_eq!(
        desk.store.get::<bool>("home-all-assets").unwrap(),
        Some(true)
    );
    assert_eq!(
        desk.store.get::<bool>("show-test-balances").unwrap(),
        Some(true)
    );
    for (w, h) in [
        (320., 568.),
        (390., 844.),
        (466., 678.),
        (951., 669.),
        (1366., 768.),
    ] {
        ui.set_desktop(w > 1000.);
        ui.set_light(w < 900.);
        ui.window().set_size(LogicalSize::new(w, h));
        snap("asset-settings");
        ui.set_settings_page(crate::SettingsPage::Assets);
        snap("asset-options");
        ui.set_settings_page(crate::SettingsPage::Overview);
    }
    desk.action(ui, "page", "0").unwrap();
    desk.funds.test_example(ui);
    desk.render(ui);
    assert_eq!(ui.get_test_total(), "120.00");
    assert_eq!(ui.get_funds_total(), "280.00");
    assert_eq!(
        ui.get_home_total().as_str(),
        format!("{:.2}", equity + super::D::from(400))
    );
    assert_eq!(ui.get_available(), available);
    assert_eq!(desk.book.equity(), equity);
    for (w, h) in [
        (320., 568.),
        (390., 844.),
        (466., 678.),
        (951., 669.),
        (1366., 768.),
    ] {
        ui.set_desktop(w > 1000.);
        ui.set_light(w < 900.);
        ui.window().set_size(LogicalSize::new(w, h));
        snap("assets-home");
        desk.action(ui, "funds-open", "").unwrap();
        snap("assets-full");
        desk.action(ui, "funds-back", "").unwrap();
    }
    desk.action(ui, "page", "4").unwrap();
    desk.action(ui, "home-all", "").unwrap();
    desk.action(ui, "page", "0").unwrap();
    assert!(!ui.get_home_all() && ui.get_show_test());
    assert_eq!(ui.get_test_total(), "120.00");
    assert_eq!(ui.get_available(), available);
    desk.action(ui, "page", "4").unwrap();
    desk.action(ui, "home-all", "").unwrap();
    desk.action(ui, "show-test", "").unwrap();
    assert_eq!(ui.get_test_total(), "—");
    assert!(ui.get_funds_rows().row_count() == 0);
    assert_eq!(desk.addresses.visible(true).len(), 1);
    desk.action(ui, "page", "0").unwrap();
    assert!(ui.get_home_all() && !ui.get_show_test());
    desk.funds.example(ui);
    desk.render(ui);
    assert_eq!(
        ui.get_home_total().as_str(),
        format!("{:.2}", equity + super::D::new(16045, 2))
    );
    assert_eq!(ui.get_available(), available);
    desk.action(ui, "page", "4").unwrap();
    desk.action(ui, "home-all", "").unwrap();
    desk.action(ui, "page", "3").unwrap();
    desk.action(ui, "funds-open", "").unwrap();
    desk.action(ui, "watch-open", "").unwrap();
    assert!(!ui.get_watch_test() && ui.get_watch_rows().row_count() == 0);
    desk.action(ui, "watch-environment", "test").unwrap();
    desk.action(ui, "watch-view", "0").unwrap();
    desk.action(ui, "watch-remove", "").unwrap();
    desk.action(ui, "watch-confirm", "").unwrap();
    assert!(desk.addresses.visible(true).is_empty());
    desk.action(ui, "watch-back", "").unwrap();
    assert_eq!(ui.get_watch_page(), 0);
    ui.set_desktop(true);
    ui.set_light(false);
    ui.window().set_size(LogicalSize::new(1366., 768.));
    desk.action(ui, "wallet-open", "").unwrap();
    assert_eq!(ui.get_wallet_page(), 1);
    desk.action(ui, "wallet-back", "").unwrap();
    desk.action(ui, "wallet-external", "").unwrap();
    assert_eq!(ui.get_funds_total(), "—");
    assert!(desk.chain.external.is_empty());
    desk.action(ui, "funds-back", "").unwrap();
    desk.chain.vault = None;
    desk.chain.render(ui);
    ui.set_page(start);
    desk.render(ui);
}
