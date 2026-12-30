//! Same exact-input quoting flow as a wallet swap, isolated from signing and exchange APIs.
use super::*;
use crate::{
    book::share::{self, Cash, Exchange},
    chain::swap,
    ChainInfo, ChainRow,
};

const CHANGED: &str = "账户、标的或支付数量已变，请重新报价";
const EXPIRED: &str = "报价已过期，请重新报价";

#[derive(Default)]
pub(super) struct Panel {
    cash: Cash,
    sell: bool,
    quote: Option<Quote>,
    last_mark: HashMap<String, Instant>,
}
pub(super) struct Quote {
    at: Instant,
    account: String,
    key: String,
    amount: String,
    sequence: u64,
    exchange: Exchange,
}

impl Quote {
    fn seconds(&self) -> i32 {
        swap::TTL.saturating_sub(self.at.elapsed().as_secs()) as i32
    }
    fn matches(&self, d: &Desk, ui: &MainWindow) -> bool {
        self.key == d.selected
            && self.amount == ui.get_share_amount().as_str()
            && self.exchange.cash == d.share_swap.cash
            && self.exchange.sell == d.share_swap.sell
            && self.sequence == d.book.sequence
    }
}

impl Desk {
    pub(super) fn share_rate(&self) -> Result<D> {
        let now = crate::book::now();
        self.fx
            .filter(|(_, at)| (now - 1800..=now).contains(at))
            .map(|(r, _)| r)
            .context("等待人民币汇率刷新")
    }
    pub(super) fn held_share_keys(&self) -> impl Iterator<Item = &str> {
        self.book
            .positions
            .iter()
            .map(|p| &p.order)
            .chain(self.book.pending.iter())
            .filter_map(|o| share::quote_key(&o.market))
    }
    pub(super) fn has_shares(&self) -> bool {
        self.held_share_keys().next().is_some()
    }
    pub(super) fn held_share_fresh(&self, key: &str) -> bool {
        self.share_swap
            .last_mark
            .get(key)
            .is_some_and(|time| time.elapsed().as_secs() < 25)
    }
    pub(super) fn mark_shares(&mut self, ticks: &[Tick]) -> Result<()> {
        if !self.personal.writer() || !self.has_shares() {
            return Ok(());
        }
        let Ok(rate) = self.share_rate() else {
            return Ok(());
        };
        let keys: HashSet<_> = self.held_share_keys().map(str::to_owned).collect();
        let mut updated = self.book.clone();
        let mut changes = false;
        let mut marks = Vec::new();
        for t in ticks
            .iter()
            .filter(|t| keys.contains(&t.key) && ashare::valid(t))
        {
            let Ok(px) = share::price(t.price, rate) else {
                continue;
            };
            marks.push(t.key.clone());
            if let Some(p) = updated
                .positions
                .iter_mut()
                .find(|p| p.order.market == t.key)
            {
                changes |= p.mark != px;
                p.mark = px;
            }
            let key = share::contract(&t.key);
            if updated.pending.iter().any(|o| o.market == key)
                || updated
                    .positions
                    .iter()
                    .any(|p| p.order.market == key && p.mark != px)
            {
                updated.mark(&key, px)?;
                changes = true;
            }
        }
        if changes {
            Store::check_book(&updated)?;
            self.persist(updated)?;
        }
        self.share_swap
            .last_mark
            .retain(|_, at| at.elapsed().as_secs() < 25);
        for key in marks {
            self.share_swap.last_mark.insert(key, Instant::now());
        }
        Ok(())
    }
    pub(super) fn clear_share_swap(&mut self, ui: &MainWindow) {
        self.share_swap.quote = None;
        self.share_swap.sell = false;
        if ui.get_share_contract() {
            Self::clear_order(ui);
            ui.set_share_contract(false);
            self.plot_dirty.set(true);
        }
        ui.set_share_amount("".into());
    }
    pub(super) fn share_enabled(&self, ui: &MainWindow) -> bool {
        ui.get_source() == ASHARE as i32
            && self.session.is_none()
            && ui.get_mode() == 0
            && share::is_stock(&self.selected)
    }
    pub(super) fn share_contract(&self, ui: &MainWindow) -> bool {
        ui.get_share_contract() && ui.get_page() == 1 && self.share_enabled(ui)
    }
    pub(super) fn paper_price(&self, key: &str) -> Result<D> {
        if let Some(underlying) = share::underlying(key) {
            let t = self.current(underlying)?;
            ensure!(ashare::valid(t) && t.key == underlying, market::READ_ONLY);
            return share::price(t.price, self.share_rate()?);
        }
        ensure!(!key.starts_with("5:"), market::READ_ONLY);
        Ok(self.current(key)?.price)
    }
    pub(super) fn share_market(&self) -> Result<(D, D)> {
        let t = self.current(&self.selected)?;
        ensure!(
            ashare::valid(t) && share::is_stock(&t.key),
            market::READ_ONLY
        );
        let rate = self.share_rate()?;
        share::price(t.price, rate)?;
        Ok((t.price, rate))
    }
    pub(super) fn render_share_swap(&self, ui: &MainWindow) {
        let enabled = self.share_enabled(ui);
        ui.set_share_enabled(enabled);
        if !enabled || ui.get_page() != 1 {
            if !ui.get_share_info().pay_unit.is_empty() {
                ui.set_share_info(Default::default());
            }
            return;
        }
        let panel = &self.share_swap;
        let token = share::token(&self.selected);
        let cash = panel.cash.symbol();
        let unit = if panel.sell { token.as_str() } else { cash };
        let available = self.book.share_available(&self.selected, panel.sell);
        let mut info = ChainInfo {
            selected: ChainRow {
                symbol: token.as_str().into(),
                ..Default::default()
            },
            sell: panel.sell,
            pay_unit: unit.into(),
            balance: format!("{available} {unit}").into(),
            sending: self.busy,
            ..Default::default()
        };
        let result = self.personal.can_write().and_then(|_| self.share_market());
        match result {
            Err(err) => {
                info.error = true;
                info.note = err.to_string().into();
            }
            Ok((cny, rate)) => {
                info.ready = true;
                let px = share::price(cny, rate).unwrap_or_default();
                info.selected.price = format!("≈ {} {cash}", fmt(px, 8)).into();
                if self.share_contract(ui) {
                    info.selected.price = format!("{} USDT", fmt(px, 8)).into();
                    if info != ui.get_share_info() {
                        ui.set_share_info(info);
                    }
                    return;
                }
                let editing = ui.get_pad_target() == "share-amount";
                let amount = if editing {
                    ui.get_draft()
                } else {
                    ui.get_share_amount()
                };
                let issue = if amount.is_empty() {
                    None
                } else {
                    self.book
                        .quote_share(&self.selected, panel.sell, panel.cash, &amount, cny, rate)
                        .err()
                };
                if let Some(err) = issue {
                    info.ready = false;
                    info.error = true;
                    info.note = err.to_string().into();
                } else if let Some(q) = panel
                    .quote
                    .as_ref()
                    .filter(|q| !editing && q.matches(self, ui))
                {
                    info.seconds = q.seconds();
                    if info.seconds > 0 {
                        let f = &q.exchange;
                        let output = f.output(&q.key);
                        info.quoted = q.amount.as_str().into();
                        info.receive = format!("{} {output}", f.receive).into();
                        info.minimum = format!("{} {output}", f.minimum).into();
                        info.fee = format!("{} {cash}", f.fee().unwrap_or_default()).into();
                        info.selected.price =
                            format!("≈ {} {cash}", fmt(f.price().unwrap_or_default(), 8)).into();
                    } else {
                        info.error = true;
                        info.note = EXPIRED.into();
                    }
                }
            }
        }
        if info != ui.get_share_info() {
            ui.set_share_info(info);
        }
    }
    fn validate_share_quote(&self, ui: &MainWindow, q: &Quote) -> Result<(D, D)> {
        ensure!(
            self.share_enabled(ui) && !ui.get_share_contract() && ui.get_page() == 1 && !self.busy,
            market::READ_ONLY
        );
        self.personal.can_write()?;
        ensure!(q.seconds() > 0, EXPIRED);
        ensure!(
            q.matches(self, ui) && q.account == self.identity()?,
            CHANGED
        );
        self.share_market()
    }
    pub(super) fn share_action(&mut self, ui: &MainWindow, op: &str, arg: &str) -> Result<()> {
        ensure!(
            self.share_enabled(ui) && ui.get_page() == 1 && !self.busy,
            market::READ_ONLY
        );
        ensure!(ui.get_pad_target().is_empty(), "请先完成输入");
        self.personal.can_write()?;
        if op == "product" {
            ensure!(matches!(arg, "0" | "1"), CHANGED);
            if (arg == "1") != ui.get_share_contract() {
                self.clear_share_swap(ui);
                Self::clear_order(ui);
                ui.set_limit_order(false);
                ui.set_show_stops(false);
                ui.set_cross(false);
                ui.set_gear("5".into());
                ui.set_share_contract(arg == "1");
                self.plot_dirty.set(true);
                self.restore_unit(ui);
                self.render(ui);
            }
            return Ok(());
        }
        ensure!(!ui.get_share_contract(), CHANGED);
        match op {
            "side" | "cash" => {
                let p = &mut self.share_swap;
                ensure!(matches!(arg, "0" | "1"), CHANGED);
                let cash = if arg == "1" { Cash::Usdt } else { Cash::Usdc };
                if op == "side" && p.sell != (arg == "1") {
                    p.sell = arg == "1";
                } else if op == "cash" && p.cash != cash {
                    p.cash = cash;
                    ui.set_share_usdt(cash == Cash::Usdt);
                } else {
                    return Ok(());
                }
                p.quote = None;
                ui.set_share_amount("".into());
            }
            "max" => {
                self.share_swap.quote = None;
                let available = self
                    .book
                    .share_available(&self.selected, self.share_swap.sell);
                ensure!(available > D::ZERO, "可用余额不足");
                ui.set_share_amount(available.to_string().into());
            }
            "quote" => {
                self.share_swap.quote = None;
                let (cny, rate) = self.share_market()?;
                let amount = ui.get_share_amount().to_string();
                let exchange = self.book.quote_share(
                    &self.selected,
                    self.share_swap.sell,
                    self.share_swap.cash,
                    &amount,
                    cny,
                    rate,
                )?;
                self.share_swap.quote = Some(Quote {
                    at: Instant::now(),
                    account: self.identity()?,
                    key: self.selected.clone(),
                    amount,
                    sequence: self.book.sequence,
                    exchange,
                });
            }
            "review" => {
                let q = self.share_swap.quote.take().context(EXPIRED)?;
                self.validate_share_quote(ui, &q)?;
                let f = &q.exchange;
                let unit = f.cash.symbol();
                let output = f.output(&q.key);
                ui.set_details(format!(
                    "{} · {}\n支付    {} {}\n预计到账    {} {output}\n最低到账    {} {output}\n预估手续费    {} {unit}\n参考行情    {} CNY\n1 USD ≈ {} CNY\n本地模拟 · 不涉及真实资金",
                    ui.get_symbol(), if f.sell {"卖出"} else {"买入"}, f.pay,f.input(&q.key),f.receive,f.minimum,f.fee()?,f.cny,f.rate
                ).into());
                self.start_confirmation(ui, q.seconds(), false);
                self.confirm_at = q.at;
                ui.set_dialog("确认模拟兑换".into());
                ui.set_confirm_label("确认兑换".into());
                self.prompt = Some(Prompt::Share(Box::new(q)));
            }
            _ => bail!("未知操作"),
        }
        Ok(())
    }
    pub(super) fn submit_share(&mut self, ui: &MainWindow, q: Quote) -> Result<()> {
        let (cny, rate) = self.validate_share_quote(ui, &q)?;
        let mut book = self.book.clone();
        let fill = book.swap_share(&q.key, &q.exchange, cny, rate)?;
        self.persist(book)?;
        self.share_swap
            .last_mark
            .insert(q.key.clone(), Instant::now());
        ui.set_share_amount("".into());
        self.note(
            ui,
            format!(
                "模拟兑换完成 · 到账 {} {}",
                fill.receive,
                fill.output(&q.key)
            ),
        );
        Ok(())
    }
    pub(super) fn open_share_sale(&mut self, ui: &MainWindow, key: &str) -> Result<()> {
        ensure!(
            self.session.is_none() && ui.get_mode() == 0 && share::is_stock(key),
            market::READ_ONLY
        );
        let qty = self.book.share_available(key, true);
        ensure!(qty > D::ZERO, "持仓已变更");
        ui.set_source(ASHARE as i32);
        ui.set_search("".into());
        ui.set_only_stars(false);
        self.choose(ui, key.into());
        self.share_swap.sell = true;
        ui.set_share_amount(qty.to_string().into());
        ui.set_page(1);
        self.refresh_at = Instant::now();
        Ok(())
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
pub(super) fn exercise(d: &mut Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::{ComponentHandle, LogicalSize};
    assert_eq!(d.selected, "5:sh600519");
    let original = d.book.clone();
    let old_fx = d.fx;
    let tick = d.tick().unwrap().clone();
    d.fx = None;
    ui.set_share_amount("100".into());
    assert!(d.action(ui, "share-quote", "").is_err());
    d.fx = Some((D::from(7), crate::book::now() - 1801));
    assert!(d.action(ui, "share-quote", "").is_err());
    d.fx = Some((D::from(7), crate::book::now()));
    d.render(ui);
    assert!(ui.get_share_enabled());
    assert!(ui.get_share_info().ready);
    assert_eq!(ui.get_share_info().pay_unit, "USDC");
    // Finish the page transition, which dismisses the previous page's keypad.
    slint::platform::update_timers_and_animations();
    ui.set_share_amount("10001".into());
    d.render_share_swap(ui);
    assert!(!ui.get_share_info().ready && ui.get_share_info().note.contains("还差"));
    ui.set_pad_target("share-amount".into());
    ui.set_draft("10025".into());
    d.action(ui, "estimate", "").unwrap();
    assert!(ui.get_share_info().note.contains("还差 25 USDC"));
    snap("ashare-short");
    assert_eq!(ui.get_pad_target(), "share-amount");
    ui.set_draft("100".into());
    ui.invoke_pad_key("done".into());
    assert_eq!(ui.get_share_amount(), "100");
    d.action(ui, "share-quote", "").unwrap();
    assert!(ui.get_share_info().seconds > 0);
    d.action(ui, "share-cash", "1").unwrap();
    assert!(ui.get_share_amount().is_empty() && ui.get_share_info().seconds == 0);
    assert!(d.action(ui, "share-review", "").is_err());
    ui.set_share_amount("100".into());
    d.action(ui, "share-quote", "").unwrap();
    ui.set_share_amount("101".into());
    assert!(d.action(ui, "share-review", "").is_err());
    ui.set_share_amount("100".into());
    d.action(ui, "share-quote", "").unwrap();
    d.share_swap.quote.as_mut().unwrap().at -= Duration::from_secs(46);
    assert!(d.action(ui, "share-review", "").is_err());
    d.action(ui, "share-quote", "").unwrap();
    d.action(ui, "share-review", "").unwrap();
    d.confirm_at -= Duration::from_secs(46);
    assert!(d.action(ui, "confirm", "").is_err());
    assert!(d.prompt.is_none());
    ui.set_flash("".into());
    d.action(ui, "share-quote", "").unwrap();
    d.action(ui, "share-review", "").unwrap();
    ui.set_mode(3);
    assert!(d.action(ui, "confirm", "").is_err());
    for n in 1..=3 {
        ui.set_mode(n);
        d.render(ui);
        assert!(!ui.get_share_enabled());
        assert!(d.action(ui, "share-quote", "").is_err());
    }
    ui.set_mode(0);
    d.action(ui, "share-quote", "").unwrap();
    d.action(ui, "share-review", "").unwrap();
    let mut moved = tick.clone();
    moved.price *= D::from(2);
    d.on_markets(ui, ASHARE, vec![moved]).unwrap();
    assert!(d.action(ui, "confirm", "").is_err());
    assert_eq!(d.book.free(), original.free());
    d.on_markets(ui, ASHARE, vec![tick.clone()]).unwrap();
    d.render(ui);
    assert_eq!(ui.get_share_info().pay_unit, "USDT");
    d.action(ui, "share-quote", "").unwrap();
    assert!(ui.get_share_info().receive.ends_with("SH600519x"));
    snap("ashare-usdt");
    ui.window().set_size(LogicalSize::new(760., 670.));
    snap("ashare-quote-fold");
    ui.set_desktop(true);
    ui.window().set_size(LogicalSize::new(1320., 820.));
    snap("ashare-quote-desktop");
    ui.set_desktop(false);
    ui.window().set_size(LogicalSize::new(390., 844.));
    d.action(ui, "share-review", "").unwrap();
    assert!(ui.get_details().contains("100 USDT"));
    snap("ashare-confirm");
    d.action(ui, "confirm", "").unwrap();
    assert!(d.action(ui, "confirm", "").is_err());
    assert_eq!(d.book.free(), original.free() - D::from(100));
    assert_eq!(d.book.positions.len(), 1);
    let p = d.book.positions[0].clone();
    let loaded = d.store.get::<Book>("book").unwrap().unwrap();
    Store::check_book(&loaded).unwrap();
    assert_eq!(loaded.positions[0].order.qty, p.order.qty);
    // Spot and leveraged paper positions must coexist on the same stock.
    let spot = d.book.clone();
    d.action(ui, "share-product", "1").unwrap();
    assert!(ui.get_show_ticket() && ui.get_share_contract());
    assert!(d.action(ui, "share-quote", "").is_err());
    d.action(ui, "order-unit", "1").unwrap();
    ui.set_quantity("2".into());
    ui.set_gear("10".into());
    d.render(ui);
    let key = share::contract(&d.selected);
    let px = d.paper_price(&key).unwrap();
    assert_eq!(px, share::price(tick.price, D::from(7)).unwrap());
    assert!(ui.get_ticket().short.valid);
    ui.set_flash("".into());
    snap("ashare-contract");
    d.action(ui, "order", "short").unwrap();
    snap("ashare-contract-confirm");
    d.action(ui, "confirm", "").unwrap();
    assert_eq!(d.book.positions.len(), 2);
    assert_eq!(d.book.positions[1].entry, px);
    assert!(!d.book.positions[1].order.long);
    assert_eq!(d.book.positions[1].margin, (px / D::from(5)).round_dp(8));
    d.action(ui, "ticket-close", "").unwrap();
    assert_eq!(ui.get_position_unit(), "张");
    d.action(ui, "position-all", "").unwrap();
    d.action(ui, "confirm", "").unwrap();
    d.confirm_after = Instant::now();
    d.action(ui, "confirm", "").unwrap();
    assert_eq!(d.book.positions.len(), 1);
    assert_eq!(
        d.book.free(),
        spot.free() - (px * D::new(1, 3)).round_dp(8) * D::TWO
    );
    ui.set_limit_order(true);
    ui.set_limit_price("210".into());
    ui.set_quantity("1".into());
    ui.set_tp("220".into());
    ui.set_sl("205".into());
    d.action(ui, "order", "long").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert_eq!(d.book.pending.len(), 1);
    let mut update = tick.clone();
    update.price = D::from(1470);
    d.on_markets(ui, ASHARE, vec![update.clone()]).unwrap();
    assert_eq!(d.book.positions[1].entry, D::from(210));
    assert!(d.book.pending.is_empty());
    update.price = D::from(1540);
    d.on_markets(ui, ASHARE, vec![update]).unwrap();
    assert!(d.book.history.last().unwrap().note.contains("止盈"));
    assert_eq!(d.book.positions.len(), 1);
    d.on_markets(ui, ASHARE, vec![tick.clone()]).unwrap();
    ui.set_limit_order(false);
    ui.set_tp("".into());
    ui.set_sl("".into());
    ui.set_quantity("1".into());
    d.action(ui, "leverage", "").unwrap();
    d.confirm_after = Instant::now();
    d.action(ui, "confirm", "").unwrap();
    ui.set_gear("2000".into());
    d.action(ui, "order", "long").unwrap();
    assert!(matches!(d.prompt, Some(Prompt::Risk(_))));
    d.confirm_after = Instant::now();
    d.action(ui, "confirm", "").unwrap();
    assert!(ui.get_final_risk() && d.book.positions.len() == 1);
    d.confirm_after = Instant::now();
    d.action(ui, "confirm", "").unwrap();
    assert!(d.book.positions[1].order.high_leverage);
    ui.set_desktop(true);
    ui.window().set_size(LogicalSize::new(1320., 820.));
    d.render(ui);
    snap("ashare-contract-desktop");
    ui.set_desktop(false);
    ui.window().set_size(LogicalSize::new(390., 844.));
    let mut down = tick.clone();
    down.price -= D::from(2);
    d.on_markets(ui, ASHARE, vec![down]).unwrap();
    assert!(d.book.history.last().unwrap().note.contains("逐仓强平"));
    assert_eq!(d.book.positions.len(), 1);
    d.action(ui, "share-product", "0").unwrap();
    assert!(!ui.get_high_leverage());
    d.book = spot;
    d.store.set("book", &d.book).unwrap();
    ui.set_flash("".into());
    let mut invalid = loaded;
    invalid.positions[0].order.kind = Kind::Swap;
    assert!(Store::check_book(&invalid).is_err());
    let mut changed = tick.clone();
    changed.price = D::from(1400);
    d.action(ui, "page", "2").unwrap();
    d.on_markets(ui, ASHARE, vec![changed]).unwrap();
    assert_eq!(d.book.positions[0].mark, D::from(200));
    d.action(ui, "select", &p.order.id.to_string()).unwrap();
    assert!(ui.get_share_info().sell);
    assert_eq!(ui.get_share_amount(), p.order.qty.to_string());
    d.action(ui, "share-cash", "0").unwrap();
    assert!(ui.get_share_amount().is_empty());
    d.action(ui, "share-max", "").unwrap();
    assert!(d.action(ui, "share-quote", "").is_ok());
    assert_eq!(ui.get_share_info().pay_unit, "SH600519x");
    assert!(ui.get_share_info().receive.ends_with("USDC"));
    ui.set_flash("".into());
    snap("ashare-sell");
    ui.window().set_size(LogicalSize::new(320., 640.));
    snap("ashare-sell-small");
    ui.window().set_size(LogicalSize::new(390., 844.));
    d.action(ui, "share-review", "").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert!(d.book.positions.is_empty());
    assert_eq!(d.book.history.len(), 2);
    assert!(d.history_detail("1:2").unwrap().contains("USDC"));
    d.on_markets(ui, ASHARE, vec![tick]).unwrap();
    d.book = original;
    d.store.set("book", &d.book).unwrap();
    d.fx = old_fx;
    d.clear_share_swap(ui);
    ui.set_flash("".into());
    d.render(ui);
}
