//! Manual orders use base units internally. Only the OKX submission boundary uses contracts.
use super::*;
use crate::{market::ContractRule, SideEstimate, TicketEstimate};

const COINS: i32 = 0;
const LOTS: i32 = 1;
const VALUE: i32 = 2;
const COST: i32 = 3;
const RANGE: &str = "数量或价格超出范围";
const RULES: &str = "合约参数不可用，请稍后刷新";
const CHANGED: &str = "行情或账户已变化，请重新核对订单";

struct Ticket {
    order: Order,
    mark: D,
    available: D,
    unit: i32,
    mode: i32,
    rule: Option<ContractRule>,
    spot_rule: Option<market::SpotRule>,
    // A local spot sale always reduces an existing holding, never opens a short.
    sale: Option<u64>,
}

struct Quote {
    base: D,
    price: D,
    margin: D,
    fee: D,
    total: D,
    remaining: D,
}

pub(super) struct Ready {
    account: String,
    order: Order,
    sale: Option<u64>,
    mode: i32,
    unit: i32,
    input: D,
    submitted_qty: D,
}

fn exact(n: D) -> String {
    n.normalize().to_string()
}

// Keep the form compact. Never round away a shortfall or the amount sent.
fn estimate_text(n: D) -> String {
    if n >= D::new(1, 1) && n.normalize().scale() > 4 {
        format!("≈{}", fmt(n, 4))
    } else {
        exact(n)
    }
}

fn down(n: D, step: D) -> D {
    (n - n % step).normalize()
}

impl Ticket {
    fn uses_lots(&self) -> bool {
        self.order.kind == Kind::Swap
            && (self.mode >= 2
                || self.unit == LOTS
                || share::underlying(&self.order.market).is_some())
    }

    fn rule(&self) -> Result<ContractRule> {
        self.rule.context(RULES)
    }

    fn price(&self) -> D {
        self.order.limit.unwrap_or(self.mark)
    }

    fn reserve_price(&self, long: bool) -> D {
        if self.sale.is_some() {
            return if self.mode == 1 && self.order.limit.is_none() {
                (self.mark * D::new(9998, 4)).round_dp(8)
            } else {
                self.price()
            };
        }
        // A marketable sell limit can fill above its limit. Cover both the
        // reservation at the limit and the immediate fill at the current price.
        let mark = if self.mode == 1 && self.order.limit.is_none() && long {
            // Default server simulation market buy slippage (ask + 2 bp).
            (self.mark * D::new(10002, 4)).round_dp(8).max(self.mark)
        } else {
            self.mark
        };
        if long && self.order.limit.is_some() {
            self.price()
        } else {
            self.price().max(mark)
        }
    }

    fn step(&self) -> Result<D> {
        if let Some(rule) = self.spot_rule {
            return Ok(rule.step.max(D::new(1, self.precision())));
        }
        if self.uses_lots() {
            let rule = self.rule()?;
            let step = rule.face.checked_mul(rule.step).context(RANGE)?.normalize();
            ensure!(step > D::ZERO && step.scale() <= self.precision(), RANGE);
            Ok(step)
        } else {
            // Generated sizes match the ledger's displayed precision. Explicit
            // coin entries can still use the local ledger's full precision.
            Ok(D::new(
                1,
                if self.sale.is_some() {
                    self.precision()
                } else {
                    8
                },
            ))
        }
    }

    fn precision(&self) -> u32 {
        if self.mode == 1 {
            8
        } else {
            12
        }
    }

    fn validate_base(&self, base: D) -> Result<()> {
        if let Some(rule) = self.spot_rule {
            rule.check(base, self.order.limit)?;
        }
        if self.uses_lots() {
            let rule = self.rule()?;
            let lots = base.checked_div(rule.face).context(RANGE)?;
            ensure!(
                lots >= rule.minimum && (lots % rule.step).is_zero(),
                "最少 {} 张 · 步长 {} 张",
                exact(rule.minimum),
                exact(rule.step)
            );
            number(&exact(lots))?;
        }
        ensure!(base > D::ZERO, "订单金额过小");
        ensure!(
            base.normalize().scale() <= self.precision(),
            "数量精度超出限制"
        );
        number(&exact(base))?;
        Ok(())
    }

    fn quote(&self, base: D, long: bool) -> Result<Quote> {
        self.validate_base(base)?;
        let order = Order {
            qty: base,
            long,
            ..self.order.clone()
        };
        let price = self.reserve_price(long);
        order.validate(self.price())?;
        let margin = order.margin(price);
        let fee = order.fee(price, false);
        let (total, remaining) = if self.sale.is_some() {
            (margin - fee, self.available - base)
        } else {
            (margin + fee, self.available - margin - fee)
        };
        Ok(Quote {
            base,
            price,
            margin,
            fee,
            total,
            remaining,
        })
    }

    fn budget_base(&self, budget: D, long: bool) -> Result<D> {
        if budget <= D::ZERO {
            return Ok(D::ZERO);
        }
        let step = self.step()?;
        let cap = D::from(1_000_000_000u64);
        if self.sale.is_some() {
            return Ok(down(budget.min(cap), step));
        }
        let price = self.reserve_price(long);
        let cost = price * (D::ONE / D::from(self.order.leverage) + self.order.fee_rate(false));
        let limit = if self.uses_lots() {
            cap.min(cap * self.rule()?.face)
        } else {
            cap
        };
        let mut base = down(budget.checked_div(cost).context(RANGE)?.min(limit), step);
        // Margin and fees round separately. Only reserve rounding headroom
        // when it is actually needed, so an exactly affordable lot still fits.
        let priced = Order {
            qty: base,
            ..self.order.clone()
        };
        if priced.margin(price) + priced.fee(price, false) > budget {
            base = down(
                (budget - D::new(1, 8))
                    .max(D::ZERO)
                    .checked_div(cost)
                    .context(RANGE)?
                    .min(limit),
                step,
            );
        }
        Ok(base)
    }

    fn estimate_input(&self, input: D, long: bool) -> Result<Quote> {
        let base = match self.unit {
            COINS => input,
            LOTS => input.checked_mul(self.rule()?.face).context(RANGE)?,
            VALUE => down(
                input.checked_div(self.price()).context(RANGE)?,
                self.step()?,
            ),
            COST => self.budget_base(input, long)?,
            _ => bail!(RANGE),
        };
        let quote = self.quote(base.normalize(), long)?;
        self.check_cap(&quote, input)?;
        Ok(quote)
    }

    fn check_cap(&self, q: &Quote, input: D) -> Result<()> {
        if self.unit == COST {
            ensure!(q.total <= input, CHANGED);
        }
        if self.unit == VALUE {
            ensure!(q.base * self.price() <= input, CHANGED);
        }
        Ok(())
    }

    fn quantity(&self, base: D) -> Result<D> {
        if self.mode >= 2 && self.order.kind == Kind::Swap {
            Ok(base
                .checked_div(self.rule()?.face)
                .context(RANGE)?
                .normalize())
        } else {
            Ok(base)
        }
    }

    fn size(&self, value: D, coin: &str) -> String {
        if let Some(r) = self.rule.filter(|_| self.uses_lots()) {
            format!("{} 张", exact(value / r.face))
        } else {
            format!("{} {coin}", exact(value))
        }
    }

    fn fill(&self, pct: u32) -> Result<D> {
        ensure!((1..=100).contains(&pct), RANGE);
        let budget = self
            .available
            .checked_mul(D::new(pct.into(), 2))
            .context(RANGE)?;
        ensure!(budget > D::ZERO, "可用余额不足");
        // The shared slider must be affordable for either direction.
        let long =
            self.order.kind != Kind::Swap || self.reserve_price(true) >= self.reserve_price(false);
        let base = self.budget_base(budget, long)?;
        let input = match self.unit {
            LOTS => base / self.rule()?.face,
            VALUE => (base * self.price()).trunc_with_scale(12),
            COST => budget.trunc_with_scale(8),
            _ => base,
        };
        number(&exact(input)).context("可用余额不足")?;
        let q = self.estimate_input(input, long)?;
        ensure!(q.remaining >= D::ZERO, "可用余额不足");
        Ok(input)
    }

    fn side(&self, input: &str, coin: &str, long: bool) -> Result<SideEstimate> {
        if self.uses_lots() {
            self.rule()?;
        }
        let max_base = self.budget_base(self.available, long)?;
        let maximum = if self.quote(max_base, long).is_ok() {
            max_base
        } else {
            D::ZERO
        };
        let mut side = SideEstimate {
            maximum: self.size(maximum, coin).into(),
            ..Default::default()
        };
        if input.trim().is_empty() {
            return Ok(side);
        }
        let q = match number(input).and_then(|v| self.estimate_input(v, long)) {
            Ok(q) => q,
            Err(e) => {
                side.error = e.to_string().into();
                return Ok(side);
            }
        };
        let spent = if self.sale.is_some() { q.base } else { q.total };
        if self.available > D::ZERO {
            side.percent = ((spent.min(self.available) / self.available) * D::from(100))
                .round()
                .try_into()
                .unwrap_or_default();
        } else {
            side.percent = 100;
        }
        side.size = if self.unit == COINS || self.unit == LOTS {
            format!("{} USDT", estimate_text(q.base * self.price())).into()
        } else {
            self.size(q.base, coin).into()
        };
        side.total = estimate_text(q.total).into();
        side.margin = estimate_text(q.margin).into();
        side.fee = estimate_text(q.fee).into();
        side.left = if q.remaining < D::ZERO || self.sale.is_some() {
            exact(q.remaining.abs())
        } else {
            estimate_text(q.remaining)
        }
        .into();
        side.shortage = q.remaining < D::ZERO;
        side.valid = !side.shortage;
        Ok(side)
    }
}

fn unit_key(ui: &MainWindow) -> String {
    format!("order-unit-{}-{}", ui.get_mode(), ui.get_source())
}

pub(super) fn supports_unit(source: i32, unit: i32) -> bool {
    if source == market::ASHARE as i32 {
        return matches!(unit, LOTS | VALUE | COST);
    }
    matches!(unit, COINS | VALUE)
        || (unit == LOTS && source == 0)
        || (unit == COST && matches!(source, 0 | 2))
}

impl Desk {
    fn ensure_ticket_market(&self, ui: &MainWindow) -> Result<()> {
        if self.share_contract(ui) && !ui.get_sell_spot() {
            return Ok(());
        }

        ensure!(
            ui.get_source() != market::ASHARE as i32
                && !self.selected.starts_with("5:")
                && !self.tick().is_some_and(|t| t.source == market::ASHARE),
            market::READ_ONLY
        );
        Ok(())
    }
    fn trading_funds(&self, ui: &MainWindow) -> Result<(D, Option<u64>)> {
        self.ensure_ticket_market(ui)?;
        let t = self.tick().context("选择交易对")?;
        ensure!(t.source == ui.get_source() as usize, CHANGED);
        let mode = ui.get_mode();
        ensure!(self.session.as_ref().map_or(0, |s| s.mode) == mode, CHANGED);
        let available = if let Some(session) = &self.session {
            ensure!(session.can_trade(), "账户为只读，无法下单");
            ensure!(
                matches!(t.source, 0 | 1),
                "联网账户仅支持 OKX 永续或指定现货"
            );
            ensure!(
                self.account_at.is_some_and(|t| t.elapsed().as_secs() < 60),
                "请先刷新并确认账户状态"
            );
            if t.source == 1 {
                ensure!(
                    self.spot_received
                        .is_some_and(|at| at.elapsed().as_secs() < 1860)
                        && self.spot_rules.contains_key(t.symbol())
                        && (mode >= 2 || self.classes.get(t.symbol()) == Some(&true)),
                    "当前现货不支持或交易规则已过期，请刷新"
                );
                ensure!(self.account.spot_loaded, "无法获取现货余额，请刷新账户");
                ensure!(
                    mode != 1 || !ui.get_limit_order(),
                    "服务器模拟现货仅支持市价"
                );
                let selling = ui.get_sell_spot();
                let coin = if selling { self.coin() } else { "USDT" };
                return Ok((
                    self.account.cash.get(coin).copied().unwrap_or_default(),
                    selling.then_some(0),
                ));
            }
            self.account.available.max(D::ZERO)
        } else {
            self.personal.can_write()?;
            self.book.free()
        };
        let (available, sale) = if ui.get_sell_spot() {
            ensure!(
                mode == 0 && t.kind() == Kind::Spot && !ui.get_limit_order(),
                "现货卖出仅支持本地市价"
            );
            self.book
                .positions
                .iter()
                .find(|p| p.order.market == t.key && p.order.kind == Kind::Spot)
                .map_or((D::ZERO, Some(0)), |p| (p.order.qty, Some(p.order.id)))
        } else {
            (available, None)
        };
        Ok((available, sale))
    }

    fn ticket(&self, ui: &MainWindow, preview: bool) -> Result<Ticket> {
        self.ensure_ticket_market(ui)?;
        let t = self.current(&self.selected)?;
        let mode = ui.get_mode();
        let (available, sale) = self.trading_funds(ui)?;
        let field = |name: &str, original: SharedString| {
            if preview && ui.get_pad_target() == name {
                ui.get_draft()
            } else {
                original
            }
        };
        let stock = self.share_contract(ui);
        let kind = if stock { Kind::Swap } else { t.kind() };
        let swap = kind == Kind::Swap;
        let unit = ui.get_order_unit();
        ensure!(supports_unit(ui.get_source(), unit), "请选择下单单位");
        let gear = field("gear", ui.get_gear());
        let leverage = if swap {
            gear.trim().parse::<u32>().context("请输入有效杠杆倍数")?
        } else {
            1
        };
        if leverage > 50 {
            ensure!(mode < 2, "直连不支持危险⚠️杠杠");
            ensure!(ui.get_high_leverage(), "请先开启危险⚠️杠杠");
        }
        let limit = if ui.get_limit_order() {
            Some(number(&field("limit-price", ui.get_limit_price())).context("请输入委托价格")?)
        } else {
            None
        };
        let order = Order {
            market: if stock {
                share::contract(&t.key)
            } else {
                t.key.clone()
            },
            kind,
            leverage,
            high_leverage: leverage > 50,
            limit,
            cross: swap && ui.get_cross(),
            long: true,
            ..Default::default()
        };
        ensure!(order.valid_leverage(), "请输入有效杠杆倍数");
        number(&exact(t.price))?;
        let rule = self
            .rules_at
            .filter(|time| time.elapsed().as_secs() < 3660 && t.source == 0)
            .and_then(|_| self.contract_rules.get(t.symbol()))
            .copied();
        // One paper contract tracks one stock. Chart data is in CNY, all
        // prices on the order, position and settlement path use USDT.
        let (mark, rule) = if stock {
            (
                self.paper_price(&order.market)?,
                Some(ContractRule {
                    face: D::ONE,
                    step: D::ONE,
                    minimum: D::ONE,
                }),
            )
        } else {
            (t.price, rule)
        };
        Ok(Ticket {
            order,
            mark,
            available,
            unit,
            mode,
            rule,
            spot_rule: if kind == Kind::Spot && mode != 0 {
                Some(*self.spot_rules.get(t.symbol()).context(CHANGED)?)
            } else {
                None
            },
            sale,
        })
    }

    fn coin(&self) -> &str {
        match self.tick() {
            Some(t) if t.source == ASHARE => "张",
            Some(t) if t.kind() == Kind::Event => "份",
            Some(t) => t.label.split('/').next().unwrap_or("币"),
            _ => "币",
        }
    }

    fn current_positions(&self) -> Vec<String> {
        if self.session.is_some() {
            self.account
                .exposure
                .iter()
                .filter(|p| p.market == self.selected)
                .map(|p| p.id.clone())
                .collect()
        } else {
            self.book
                .positions
                .iter()
                .filter(|p| {
                    if share::is_stock(&self.selected) {
                        share::underlying(&p.order.market) == Some(self.selected.as_str())
                    } else {
                        p.order.market == self.selected
                    }
                })
                .map(|p| p.order.id.to_string())
                .collect()
        }
    }

    pub(super) fn manage_current(&mut self, ui: &MainWindow) -> Result<()> {
        let tick = self.current(&self.selected)?;
        ensure!(
            ui.get_page() == 1 && (tick.kind() == Kind::Swap || self.share_contract(ui)),
            CHANGED
        );
        self.trading_funds(ui)?;
        let positions = self.current_positions();
        match positions.as_slice() {
            [] => bail!("当前合约暂无持仓"),
            [id] if self.session.is_none() || !self.account.incomplete => self.manage(ui, id, true),
            _ => {
                // Hedge mode may have more than one side. Never pick one implicitly.
                ui.set_tab(0);
                ui.set_account_search(tick.symbol().into());
                ui.set_page(2);
                self.sync_at = Instant::now();
                Ok(())
            }
        }
    }

    pub(super) fn render_ticket(&self, ui: &MainWindow) {
        let coin = self.coin();
        let mut view = TicketEstimate {
            coin: coin.into(),
            has_position: self.trading_funds(ui).is_ok() && !self.current_positions().is_empty(),
            ..Default::default()
        };
        let mut estimate = || -> Result<()> {
            let t = self.ticket(ui, true)?;
            view.available = exact(t.available).into();
            let input = if ui.get_pad_target() == "quantity" {
                ui.get_draft()
            } else {
                ui.get_quantity()
            };
            view.buy = t.side(&input, coin, true)?;
            if t.order.kind == Kind::Swap {
                view.short = t.side(&input, coin, false)?;
            }
            Ok(())
        };
        if let Err(e) = estimate() {
            // An unfinished limit price shouldn't hide a current account balance.
            if let Ok((free, _)) = self.trading_funds(ui) {
                view.available = exact(free).into();
            }
            view.error = e.to_string().into();
            view.buy = Default::default();
            view.short = Default::default();
        }
        if (self.share_contract(ui) || self.tick().is_some_and(|t| t.kind() == Kind::Swap))
            && !ui.get_tool_cooldown().is_empty()
        {
            view.buy.valid = false;
            view.short.valid = false;
            view.error = ui.get_tool_cooldown();
        }
        if ui.get_ticket() != view {
            ui.set_ticket(view);
        }
    }

    pub(super) fn size_order(&self, ui: &MainWindow, pct: u32) -> Result<()> {
        let result = if pct == 0 {
            Ok(String::new())
        } else {
            self.ticket(ui, false).and_then(|t| t.fill(pct)).map(exact)
        };
        if result.is_err() {
            ui.set_quantity("".into());
            self.render_ticket(ui);
        }
        ui.set_quantity(result?.into());
        Ok(())
    }

    pub(super) fn restore_unit(&self, ui: &MainWindow) {
        if ui.get_source() == market::ASHARE as i32 {
            ui.set_order_unit(
                self.store
                    .get::<i32>(&unit_key(ui))
                    .ok()
                    .flatten()
                    .filter(|n| supports_unit(ui.get_source(), *n))
                    .unwrap_or(LOTS),
            );
            return;
        }
        if ui.get_mode() == 1 && ui.get_source() == 1 {
            ui.set_limit_order(false);
        }
        if ui.get_mode() == 0 {
            if let Some(units) = self.personal.units() {
                ui.set_order_unit(
                    units
                        .get(ui.get_source() as usize)
                        .copied()
                        .unwrap_or(COINS),
                );
                return;
            }
        }
        let default = if ui.get_source() == 0 && ui.get_mode() >= 2 {
            LOTS
        } else {
            COINS
        };
        ui.set_order_unit(
            self.store
                .get::<i32>(&unit_key(ui))
                .ok()
                .flatten()
                .filter(|&unit| supports_unit(ui.get_source(), unit))
                .unwrap_or(default),
        );
    }

    pub(super) fn switch_unit(&self, ui: &MainWindow, unit: i32) -> Result<()> {
        ensure!(supports_unit(ui.get_source(), unit), "请选择下单单位");
        if ui.get_mode() != 0 || !self.personal.active() || self.share_contract(ui) {
            self.store.set(&unit_key(ui), &unit)?;
        }
        if unit != ui.get_order_unit() {
            // Never reinterpret a number previously entered in another denomination.
            ui.set_quantity("".into());
            ui.set_order_unit(unit);
        }
        ui.set_unit_picker(false);
        Ok(())
    }

    pub(super) fn prepare(&mut self, ui: &MainWindow, long: bool) -> Result<()> {
        self.ensure_ticket_market(ui)?;
        if self.share_contract(ui) || self.tick().is_some_and(|t| t.kind() == Kind::Swap) {
            self.ensure_open_allowed()?;
        }
        let t = self.ticket(ui, false)?;
        let input = number(&ui.get_quantity())?;
        let q = t.estimate_input(input, long)?;
        ensure!(
            q.remaining >= D::ZERO,
            "可用余额不足 · 还差 {} {}",
            exact(-q.remaining),
            if t.sale.is_some() {
                self.coin()
            } else {
                "USDT"
            }
        );
        let mut o = Order {
            long,
            qty: q.base,
            ..t.order.clone()
        };
        if o.kind == Kind::Swap && t.mode < 2 {
            o.tp = optional(ui.get_tp())?;
            o.sl = optional(ui.get_sl())?;
        }
        o.validate(t.price())?;
        let side = if t.sale.is_some() {
            "卖出"
        } else if !long {
            "开空"
        } else if o.kind == Kind::Swap {
            "开多"
        } else {
            "买入"
        };
        let kind = if o.limit.is_some() {
            "限价"
        } else {
            "市价"
        };
        let mut text = format!(
            "{} · {}\n{kind} {side}  {}  @  {}",
            ui.get_scope(),
            ui.get_symbol(),
            t.size(o.qty, self.coin()),
            exact(t.price())
        );
        if self.share_contract(ui) {
            let (cny, rate) = self.share_market()?;
            text.push_str(&format!(
                " USDT\nA 股模拟合约 · 1 张对应 1 股\n参考行情    {cny} CNY · 1 USD ≈ {rate} CNY"
            ));
        } else if t.uses_lots() {
            text.push_str(&format!("  ·  {} {}", exact(o.qty), self.coin()));
        }
        if o.kind == Kind::Swap {
            text.push_str(&format!(
                "\n{} · {}× · 保证金 {} USDT",
                if o.cross { "全仓" } else { "逐仓" },
                o.leverage,
                exact(q.margin)
            ));
        }
        for (label, value) in [("止盈价", o.tp), ("止损价", o.sl)] {
            if let Some(amount) = value {
                text.push_str(&format!("\n{label} {} USDT", exact(amount)));
            }
        }
        if q.price != t.price() {
            text.push_str(&format!("\n估算价格 {} USDT", exact(q.price)));
        }
        text.push_str(&format!(
            "\n预估手续费 {} USDT\n{} {} USDT\n{} {} {}",
            exact(q.fee),
            if t.sale.is_some() {
                "预计到账"
            } else {
                "预计占用"
            },
            exact(q.total),
            if t.sale.is_some() {
                "剩余持币"
            } else {
                "下单后可用"
            },
            exact(q.remaining),
            if t.sale.is_some() {
                self.coin()
            } else {
                "USDT"
            }
        ));
        if t.order.kind == Kind::Spot && t.mode != 0 {
            text.push_str(
                if self.classes.get(self.tick().context(CHANGED)?.symbol()) == Some(&true) {
                    "\n代币化股票 · 全额现货，不使用杠杆。"
                } else {
                    "\nOKX 全额现货 · USDT 结算，不使用杠杆。"
                },
            );
        }
        if t.mode == 3 {
            text.push_str("\n实盘委托将提交至 OKX，成交后无法撤回。");
        }
        if t.mode != 0 {
            text.push_str("\n按 0.05% 估算，实际以成交为准。");
        }
        let high = o.high_leverage;
        let ready = Ready {
            account: self.identity()?,
            submitted_qty: t.quantity(o.qty)?,
            order: o,
            sale: t.sale,
            mode: t.mode,
            unit: t.unit,
            input,
        };
        self.start_confirmation(ui, 30, high || t.mode == 3);
        if high {
            text.push_str("\n危险⚠️杠杠，价格轻微波动即可强平。");
            ui.set_risk(true);
            ui.set_dialog("高倍风险确认 1/2".into());
            self.prompt = Some(Prompt::Risk(ready));
        } else {
            self.prompt = Some(Prompt::Entry(ready));
            ui.set_dialog("确认委托".into());
        }
        ui.set_details(text.into());
        Ok(())
    }

    pub(super) fn submit_entry(&mut self, ui: &MainWindow, ready: Ready) -> Result<()> {
        ensure!(
            self.confirm_at.elapsed().as_secs() < 30,
            "确认超时，请重新核对订单"
        );
        let t = self.ticket(ui, false)?;
        let mut o = ready.order;
        ensure!(
            self.identity()? == ready.account
                && t.mode == ready.mode
                && t.unit == ready.unit
                && t.sale == ready.sale
                && t.order.market == o.market
                && t.order.leverage == o.leverage
                && t.order.cross == o.cross
                && t.order.limit == o.limit
                && t.quantity(o.qty)? == ready.submitted_qty,
            CHANGED
        );
        let q = t.quote(o.qty, o.long)?;
        t.check_cap(&q, ready.input)?;
        ensure!(q.remaining >= D::ZERO, "可用余额不足");
        if share::underlying(&o.market).is_some() {
            ensure!(
                self.share_contract(ui)
                    && t.mode == 0
                    && share::valid_contract(&o)
                    && ui.get_quantity().trim().parse::<D>()? == ready.input
                    && optional(ui.get_tp())? == o.tp
                    && optional(ui.get_sl())? == o.sl,
                CHANGED
            );
            self.ensure_open_allowed()?;
            let mut b = self.book.clone();
            b.place(o, t.mark)?;
            Store::check_book(&b)?;
            self.persist(b)?;
            ui.set_quantity("".into());
            self.note(ui, "模拟委托已提交");
            return Ok(());
        }
        let op = if o.kind == Kind::Spot && t.mode != 0 {
            Operation::Spot {
                order: o,
                sell: ready.sale.is_some(),
            }
        } else if let Some(id) = ready.sale {
            Operation::Close(id.to_string(), Some(o.qty))
        } else {
            o.qty = ready.submitted_qty;
            Operation::Open(o)
        };
        self.execute(ui, op)
    }
}

#[cfg(test)]
pub(super) fn exercise(
    d: &mut Desk,
    ui: &MainWindow,
    snap: &impl Fn(&str),
    tap: &impl Fn(f32, f32),
) {
    use slint::{ComponentHandle, LogicalSize, Model};
    let previous = d.book.clone();
    let original = d.selected.clone();
    let market = original.trim_start_matches("0:").to_owned();
    d.contract_rules.insert(
        market,
        ContractRule {
            face: D::new(1, 2),
            step: D::new(1, 2),
            minimum: D::new(1, 2),
        },
    );
    d.rules_at = Some(Instant::now());
    d.action(ui, "language", "0").unwrap();
    ui.set_flash("".into());
    ui.set_gear("10".into());
    d.book.balance = D::from(100);
    let rows = (0..6)
        .map(|i| {
            (
                format!("1999.{}", 9 - i),
                format!("{}.50", i + 2),
                format!("2000.{i}"),
                format!("{}.12", 8 - i),
            )
        })
        .collect();
    d.process(ui, Update::Depth(original.clone(), Ok(rows)))
        .unwrap();
    d.action(ui, "order-unit", "1").unwrap();
    ui.set_quantity("50".into());
    d.render(ui);
    let shortage = ui.get_ticket().buy;
    assert_eq!(shortage.left, "0.5");
    assert_eq!(shortage.total, "100.5");
    assert!(!shortage.valid && shortage.shortage);
    assert!(d.action(ui, "order", "long").is_err() && d.prompt.is_none());
    snap("ticket-short");
    let pressed = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = pressed.clone();
    ui.on_action(move |key, arg| {
        if key != "estimate" {
            log.borrow_mut().push((key.to_string(), arg.to_string()));
        }
    });
    slint::platform::update_timers_and_animations();
    // Inline news is 60 logical pixels plus the vertical layout gap.
    let offset = 37.
        + 67.
        + if ui.get_trade_preview_height() > 0. {
            ui.get_trade_preview_height() + 7.
        } else {
            0.
        };
    tap(60., 650. + offset);
    assert!(
        pressed.borrow().is_empty(),
        "insufficient funds must block submission"
    );
    tap(120., 375. + offset);
    assert_eq!(
        pressed.borrow_mut().pop(),
        Some(("size".to_owned(), "50".to_owned()))
    );
    tap(180., 337. + offset);
    assert!(ui.get_unit_picker());
    snap("ticket-picker");
    slint::platform::update_timers_and_animations();
    tap(180., 707.);
    tap(185., 807.);
    assert_eq!(
        pressed.borrow_mut().pop(),
        Some(("order-unit".to_owned(), "3".to_owned()))
    );
    ui.on_action(|_, _| {});
    ui.set_order_unit(0);
    d.restore_unit(ui);
    assert_eq!(ui.get_order_unit(), LOTS);
    d.action(ui, "order-unit", "3").unwrap();
    assert!(ui.get_quantity().is_empty());
    ui.set_quantity("75".into());
    d.render(ui);
    assert!(ui.get_ticket().buy.valid);
    snap("ticket-cost");
    ui.set_limit_order(true);
    d.render_ticket(ui);
    assert_eq!(ui.get_ticket().available, "100");
    assert!(!ui.get_ticket().buy.valid);
    ui.set_limit_order(false);
    ui.global::<crate::Editing>()
        .invoke_number("quantity".into(), ui.get_quantity());
    ui.invoke_pad_key("0".into());
    d.action(ui, "estimate", "").unwrap();
    assert!(ui.get_ticket().buy.shortage);
    snap("ticket-pad");
    ui.invoke_pad_key("cancel".into());
    d.action(ui, "estimate", "").unwrap();
    assert_eq!(ui.get_quantity(), "75");
    assert!(ui.get_ticket().buy.valid);
    for (w, h) in [(320., 640.), (430., 932.), (951., 669.), (390., 844.)] {
        ui.window().set_size(LogicalSize::new(w, h));
        ui.set_right_inset(if w == 951. { 84. } else { 0. });
        snap("ticket-size");
        assert_eq!(ui.get_order_unit(), COST);
        assert_eq!(ui.get_quantity(), "75");
    }
    super::trade_activity::exercise(d, ui, snap, tap);
    assert_eq!(ui.get_quantity(), "75");
    d.action(ui, "order", "long").unwrap();
    assert!(ui.get_details().contains("预计占用"));
    d.book.balance = D::from(50);
    assert!(d.action(ui, "confirm", "").is_err());
    assert!(d.book.positions.is_empty());
    d.book.balance = D::from(100);
    d.action(ui, "order-unit", "1").unwrap();
    ui.set_cross(false);
    ui.set_quantity("10".into());
    d.action(ui, "order", "long").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert_eq!(d.book.positions[0].order.qty, D::new(1, 1));
    assert!(ui.get_ticket().has_position);
    ui.set_trade_filter(crate::TradeFilter {
        assets: true,
        ..Default::default()
    });
    d.render(ui);
    assert_eq!(ui.get_trade_feed().positions, 1);
    ui.window().set_size(LogicalSize::new(390., 1320.));
    snap("trade-position");
    ui.window().set_size(LogicalSize::new(390., 844.));
    let id = d.book.positions[0].order.id.to_string();
    assert!(d.action(ui, "activity-cancel", &id).is_err());
    d.action(ui, "activity-manage", &id).unwrap();
    assert_eq!(ui.get_dialog(), "市价平仓");
    d.action(ui, "dismiss", "").unwrap();
    ui.set_trade_filter(Default::default());
    d.action(ui, "ticket-close", "").unwrap();
    assert!(ui.get_need_amount() && ui.get_dialog() == "市价平仓");
    d.action(ui, "dismiss", "").unwrap();
    assert_eq!(d.book.positions[0].order.qty, D::new(1, 1));
    super::positions::exercise(d, ui, snap);
    d.book.positions.clear();
    d.book.balance = D::from(100);
    let mut spot = d.tick().unwrap().clone();
    spot.key = "1:XAAPL-USDT".into();
    spot.label = "XAAPL/USDT".into();
    spot.source = 1;
    d.classes.insert("XAAPL-USDT".into(), true);
    d.selected = spot.key.clone();
    d.ticks.insert(1, vec![spot]);
    d.received.insert(1, Instant::now());
    ui.set_source(1);
    ui.set_light(true);
    ui.set_flash("".into());
    d.action(ui, "order-unit", "2").unwrap();
    d.action(ui, "size", "100").unwrap();
    snap("ticket-spot");
    d.action(ui, "order", "long").unwrap();
    d.action(ui, "confirm", "").unwrap();
    let bought = d.book.positions[0].order.qty;
    ui.set_trade_filter(crate::TradeFilter {
        assets: true,
        holdings: 2,
        ..Default::default()
    });
    d.render(ui);
    let assets = ui.get_trade_feed();
    assert_eq!(assets.positions, 0);
    assert_eq!(assets.cards.row_count(), 2);
    assert_eq!(assets.cards.row_data(1).unwrap().title, "XAAPL/USDT");
    ui.set_trade_filter(Default::default());
    d.action(ui, "spot-side", "sell").unwrap();
    d.action(ui, "order-unit", "0").unwrap();
    d.action(ui, "size", "50").unwrap();
    let sold = number(&ui.get_quantity()).unwrap();
    assert!(sold > D::ZERO && sold < bought);
    d.action(ui, "order", "long").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert_eq!(d.book.positions[0].order.qty, bought - sold);
    assert!(ui.get_stock_spot());
    d.action(ui, "page", "2").unwrap();
    d.action(ui, "tab", "2").unwrap();
    let row = ui.get_rows().row_data(0).unwrap();
    d.action(ui, "select", &row.key).unwrap();
    let details = ui.get_history_details();
    assert!(
        details.contains("卖出") && details.contains("成交金额") && details.contains("平仓净收益")
    );
    snap("mobile-spot-receipt");
    assert_eq!(ui.get_history_details(), details);
    ui.invoke_navigate_back();
    assert!(ui.get_history_details().is_empty());
    d.action(ui, "tab", "0").unwrap();
    d.action(ui, "page", "1").unwrap();
    ui.set_light(false);
    ui.set_source(0);
    d.action(ui, "language", "3").unwrap();
    ui.set_flash("".into());
    d.selected = original;
    d.received.remove(&0);
    d.render(ui);
    assert!(!ui.get_ticket().buy.valid && !ui.get_ticket().error.is_empty());
    d.received.insert(0, Instant::now());
    d.action(ui, "order-unit", "0").unwrap();
    d.persist(previous).unwrap();
    Desk::clear_order(ui);
    d.render(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(unit: i32, mode: i32) -> Ticket {
        Ticket {
            order: Order {
                kind: Kind::Swap,
                leverage: 10,
                long: true,
                ..Default::default()
            },
            mark: D::from(50000),
            available: D::from(100),
            unit,
            mode,
            spot_rule: None,
            rule: Some(ContractRule {
                face: D::new(1, 2),
                step: D::new(25, 2),
                minimum: D::new(5, 1),
            }),
            sale: None,
        }
    }

    #[test]
    fn four_units_convert_once_and_obey_lot_grid() {
        for mode in [0, 1, 2, 3] {
            let mut t = sample(LOTS, mode);
            let q = t.estimate_input(D::ONE, true).unwrap();
            assert_eq!(q.base, D::new(1, 2));
            assert_eq!(
                t.quantity(q.base).unwrap(),
                if mode >= 2 { D::ONE } else { q.base }
            );
            assert!(t.estimate_input(D::new(25, 2), true).is_err());
            assert!(t.estimate_input(D::new(51, 2), true).is_err());
            t.unit = COINS;
            assert_eq!(t.estimate_input(D::new(1, 2), true).unwrap().base, q.base);
            t.unit = VALUE;
            assert_eq!(t.estimate_input(D::from(500), true).unwrap().base, q.base);
            t.unit = COST;
            assert_eq!(t.estimate_input(q.total, true).unwrap().base, q.base);
            if mode >= 2 {
                t.unit = VALUE;
                assert_eq!(t.estimate_input(D::from(624), true).unwrap().base, q.base);
                t.rule = None;
                assert!(t.estimate_input(D::from(624), true).is_err());
            }
        }
    }

    #[test]
    fn adjusting_leverage_keeps_cost_budget_or_number_of_contracts() {
        let mut t = sample(COST, 0);
        let budget = D::from(100);
        let before = t.estimate_input(budget, true).unwrap();
        t.order.leverage = 20;
        let after = t.estimate_input(budget, true).unwrap();
        assert!(before.base < after.base && before.total <= budget && after.total <= budget);
        assert!((before.total - after.total).abs() <= D::new(1, 4));
        t.unit = LOTS;
        let after = t.estimate_input(D::ONE, true).unwrap();
        t.order.leverage = 10;
        let before = t.estimate_input(D::ONE, true).unwrap();
        assert_eq!(before.base, after.base);
        assert_eq!(before.margin, after.margin * D::from(2));
        assert_eq!(before.total, D::new(5025, 2));
        t.available = before.margin;
        let side = t.side("1", "BTC", true).unwrap();
        assert!(side.shortage && !side.valid);
        assert_eq!(side.left, "0.25");
    }

    #[test]
    fn slider_rounds_down_for_either_side_and_matches_local_ledger() {
        for mode in [0, 1, 2, 3] {
            for unit in [COINS, LOTS, VALUE, COST] {
                let mut t = sample(unit, mode);
                t.available = D::from(10_000);
                for limit in [None, Some(D::from(47990)), Some(D::from(50990))] {
                    t.order.limit = limit;
                    for percent in [1, 25, 33, 50, 75, 100] {
                        let input = t.fill(percent).unwrap();
                        for long in [true, false] {
                            let q = t.estimate_input(input, long).unwrap();
                            assert!(q.total <= t.available * D::new(percent.into(), 2));
                            if mode == 0 {
                                let mut b = Book::default();
                                b.place(
                                    Order {
                                        long,
                                        qty: q.base,
                                        ..t.order.clone()
                                    },
                                    t.mark,
                                )
                                .unwrap();
                                assert!(b.free() >= q.remaining);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn tokenized_equity_cash_buy_and_sale_follow_spot_grid() {
        let mut t = sample(VALUE, 1);
        t.order.kind = Kind::Spot;
        t.order.leverage = 1;
        t.mark = 200.into();
        t.spot_rule = Some(market::SpotRule {
            step: D::new(1, 5),
            minimum: D::new(1, 2),
            tick: D::new(1, 2),
        });
        assert!(!t.uses_lots());
        let q = t.estimate_input(50.into(), true).unwrap();
        assert_eq!(q.base, D::new(25, 2));
        assert_eq!(q.price, D::new(20004, 2));
        t.available = q.base;
        t.sale = Some(0);
        let sell = t.estimate_input(50.into(), true).unwrap();
        assert_eq!(sell.price, D::new(19996, 2));
        assert_eq!(sell.remaining, D::ZERO);
        t.mode = 3;
        t.unit = COINS;
        t.order.limit = Some(D::from(190));
        assert_eq!(
            t.estimate_input(t.available, true).unwrap().price,
            D::from(190)
        );
        assert!(t.estimate_input(D::new(251001, 6), true).is_err());
        assert!(t.estimate_input(D::new(26, 2), true).unwrap().remaining < D::ZERO);
    }

    #[test]
    fn spot_fee_maximum_zero_balance_and_partial_sale() {
        let mut t = sample(VALUE, 0);
        t.order.kind = Kind::Spot;
        t.order.leverage = 1;
        let buy = t.estimate_input(D::from(100), true).unwrap();
        assert_eq!(buy.total, D::new(10005, 2));
        assert!(t.side("100", "BTC", true).unwrap().shortage);
        assert!(
            t.estimate_input(t.fill(100).unwrap(), true)
                .unwrap()
                .remaining
                >= D::ZERO
        );
        t.available = D::ZERO;
        assert!(t.fill(100).is_err());
        assert_eq!(t.side("", "BTC", true).unwrap().maximum, "0 BTC");
        t.sale = Some(1);
        t.available = D::new(1, 2);
        let sell = t.estimate_input(t.fill(50).unwrap(), true).unwrap();
        assert_eq!(sell.total, D::new(249875, 3));
        assert_eq!(sell.remaining, D::new(5, 3));
        assert!(t.side("501", "BTC", true).unwrap().shortage);
    }
}
