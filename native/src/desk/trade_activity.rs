//! Read-only projections of the same account and wallet snapshots as the other
//! tabs. Actions go back through the existing ticket or confirmation workflow.
use super::*;
use crate::{session::CurrencyBalance, TradeCard, TradeFeed, TradeFilter, TradeMetric};
use slint::Model;

fn amount(n: D) -> String {
    n.normalize().to_string()
}

fn estimate(n: D) -> String {
    let rounded = n.round_dp(6);
    amount(if rounded.is_zero() { n } else { rounded })
}

fn profit(value: Option<D>, ratio: Option<D>, unit: &str) -> SharedString {
    let Some(value) = value else {
        return SharedString::default();
    };
    let sign = if value > D::ZERO { "+" } else { "" };
    let rate = ratio
        .and_then(|r| r.checked_mul(D::from(100)))
        .map(|r| format!(" ({}%)", fmt(r, 2)))
        .unwrap_or_default();
    format!("{sign}{} {unit}{rate}", estimate(value)).into()
}

fn field(fields: &mut Vec<TradeMetric>, title: &str, value: Option<D>, usd: Option<D>) {
    if let Some(value) = value {
        fields.push(TradeMetric {
            label: title.into(),
            value: amount(value).into(),
            sub: usd
                .map(|n| format!("≈ ${}", estimate(n)))
                .unwrap_or_default()
                .into(),
        });
    }
}

// Compare canonical keys for orders and positions. Currency balances instead
// belong to either leg of the selected product, never a substring of its name.
fn matches_coin(key: &str, coin: &str) -> bool {
    let Some((source, symbol)) = key.split_once(':') else {
        return false;
    };
    let pair = match source {
        "0" | "1" | "3" => symbol.trim_end_matches("-SWAP").split_once('-'),
        "2" => symbol.strip_suffix("USDT").map(|base| (base, "USDT")),
        _ => None,
    };
    pair.is_some_and(|(base, quote)| !coin.is_empty() && (coin == base || coin == quote))
}

fn order_matches(row: &Item, category: i32) -> bool {
    match category {
        0 => true,
        1 => matches!(row.order_type.as_str(), "limit" | "market"),
        2 => matches!(
            row.order_type.as_str(),
            "post_only" | "fok" | "ioc" | "optimal_limit_ioc"
        ),
        3 => row.attached_stops || matches!(row.order_type.as_str(), "conditional" | "oco"),
        4 => row.order_type == "move_order_stop",
        5 => row.order_type == "trigger",
        _ => false,
    }
}

fn order_card(row: &Item, writable: bool) -> TradeCard {
    let mut fields = vec![];
    field(
        &mut fields,
        "委托价",
        row.value.parse().ok().filter(|n| *n > D::ZERO),
        None,
    );
    let kind = match row.order_type.as_str() {
        "limit" => "限价",
        "market" => "市价",
        s => s,
    };
    let note = [
        kind,
        &row.caption,
        if row.attached_stops {
            "止盈止损"
        } else {
            ""
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    TradeCard {
        key: row.id.as_str().into(),
        title: row.title.as_str().into(),
        note: note.into(),
        fields: model(fields),
        op: if writable && !row.id.is_empty() {
            "activity-cancel"
        } else {
            ""
        }
        .into(),
        ..Default::default()
    }
}

fn position_card(row: &Item, a: &Account, writable: bool) -> TradeCard {
    let mut fields = vec![];
    let mut card = TradeCard {
        title: row.title.as_str().into(),
        note: row.caption.as_str().into(),
        key: row.id.as_str().into(),
        op: if writable && !row.id.is_empty() {
            "activity-manage"
        } else {
            ""
        }
        .into(),
        ..Default::default()
    };
    if let Some(p) = &row.position {
        if p.spot {
            card.note = format!("现货资产 · #{}", row.id).into();
            field(&mut fields, "余额", Some(p.quantity), None);
        }
        field(
            &mut fields,
            if p.spot { "成本价" } else { "开仓均价" },
            p.entry,
            None,
        );
        field(&mut fields, "标记价格", p.mark, None);
        field(&mut fields, "保证金", p.margin, None);
        card.pnl = profit(p.pnl, p.ratio, "USDT");
        card.gain = p.pnl.is_some_and(|v| v >= D::ZERO);
    }
    if let Some(&(tp, sl)) = a.stops.get(&row.id) {
        field(&mut fields, "止盈价", tp, None);
        field(&mut fields, "止损价", sl, None);
    }
    card.fields = model(fields);
    card
}

fn coin_card(
    coin: &str,
    c: &CurrencyBalance,
    direct: bool,
    price: Option<D>,
    sell: bool,
) -> Option<TradeCard> {
    if ![c.equity, c.cash, c.frozen, c.available]
        .into_iter()
        .flatten()
        .any(|n| !n.is_zero())
    {
        return None;
    }
    let mut fields = vec![];
    let unit = c
        .usd
        .zip(c.equity)
        .and_then(|(usd, qty)| usd.checked_div(qty))
        .filter(|v| *v > D::ZERO);
    let valuation = |v: Option<D>| v.zip(unit).and_then(|(n, p)| n.checked_mul(p));
    field(
        &mut fields,
        if !direct && coin == "USDT" {
            "账户权益"
        } else {
            "币种权益"
        },
        c.equity,
        c.usd,
    );
    if c.equity.is_none() {
        field(&mut fields, "余额", c.cash, valuation(c.cash));
    }
    let liquidity = |fields: &mut Vec<TradeMetric>| {
        field(fields, "占用", c.frozen, valuation(c.frozen));
        field(fields, "可用", c.available, valuation(c.available));
    };
    if c.cost.is_none() {
        liquidity(&mut fields);
    }
    field(
        &mut fields,
        if direct {
            "成本价 (USD)"
        } else {
            "成本价 (USDT)"
        },
        c.cost,
        None,
    );
    if price.is_some() {
        field(&mut fields, "最新价 (USDT)", price, None);
    } else if c.mark.is_some() {
        field(&mut fields, "标记价 (USDT)", c.mark, None);
    } else if c.cost.is_some() {
        field(
            &mut fields,
            "参考价 (USD)",
            unit.map(|v| v.round_dp(10)).filter(|v| !v.is_zero()),
            None,
        );
    }
    if c.equity.is_some() {
        field(&mut fields, "余额", c.cash, valuation(c.cash));
    }
    if c.cost.is_some() {
        liquidity(&mut fields);
    }
    Some(TradeCard {
        key: format!("{coin}-USDT").into(),
        title: coin.into(),
        pnl: profit(c.pnl, c.pnl_ratio, if direct { "USD" } else { "USDT" }),
        gain: c.pnl.is_some_and(|v| v >= D::ZERO),
        fields: model(fields),
        op: if sell { "activity-spot" } else { "" }.into(),
        ..Default::default()
    })
}

impl Desk {
    fn spot_ticket_available(&self, a: &Account, symbol: &str) -> bool {
        let Some(coin) = symbol.strip_suffix("-USDT") else {
            return false;
        };
        a.spot_loaded
            && a.cash.get(coin).is_some_and(|q| *q > D::ZERO)
            && self.spot_rules.contains_key(symbol)
            && self
                .session
                .as_ref()
                .is_some_and(|s| s.mode >= 2 || self.classes.get(symbol) == Some(&true))
    }

    fn activity_feed(
        &self,
        a: &Account,
        view: TradeFilter,
        show_test: bool,
        loading: bool,
        partial: bool,
    ) -> TradeFeed {
        let local = self.session.is_none();
        let direct = self.session.as_ref().is_some_and(|s| s.mode >= 2);
        let stale = !local
            && self
                .account_at
                .is_none_or(|at| at.elapsed().as_secs() >= 60);
        let writable = !stale
            && self.session.as_ref().map_or_else(
                || self.personal.can_write().is_ok(),
                |s| s.can_trade() && !s.expired(),
            );
        let relevant = |row: &&Item| {
            !view.current
                || row.market == self.selected
                || share::underlying(&row.market) == Some(self.selected.as_str())
        };
        let positions = a.positions.iter().filter(relevant);
        let orders = a
            .orders
            .iter()
            .filter(relevant)
            .filter(|r| order_matches(r, view.orders));
        let is_spot = |row: &Item| row.position.as_ref().is_some_and(|p| p.spot);
        let mut feed = TradeFeed {
            orders: orders.clone().count() as i32,
            positions: positions.clone().filter(|r| !is_spot(r)).count() as i32,
            ..Default::default()
        };
        let mut cards = vec![];
        let limit = 6 * (1 + view.extra.max(0) as usize);
        let mut hint = "";
        if !view.assets {
            cards.extend(orders.take(limit + 1).map(|row| order_card(row, writable)));
            if view.orders == 3 {
                // A position with attached protection is not itself a cancellable order.
                cards.extend(
                    positions
                        .filter(|r| r.attached_stops)
                        .take((limit + 1).saturating_sub(cards.len()))
                        .map(|r| position_card(r, a, writable)),
                );
                hint = "仅显示关联止盈止损，独立策略委托未接入。";
            } else if matches!(view.orders, 4 | 5) && cards.is_empty() {
                hint = "当前账户未接入此类委托。";
            } else if a.orders_partial || direct && !a.spot_orders_loaded {
                hint = "委托数据不完整，请刷新。";
            }
        } else {
            let (all, spot, wallets) = (view.holdings == 0, view.holdings == 2, view.holdings == 3);
            if all || view.holdings == 1 {
                cards.extend(
                    positions
                        .clone()
                        .filter(|r| !is_spot(r))
                        .take(limit + 1)
                        .map(|r| position_card(r, a, writable)),
                );
                if a.incomplete {
                    hint = "仓位数据不完整，请刷新。";
                }
            }
            if all || spot {
                for (coin, c) in &a.coins {
                    if cards.len() > limit {
                        break;
                    }
                    if view.current && !matches_coin(&self.selected, coin) {
                        continue;
                    }
                    let symbol = format!("{coin}-USDT");
                    let price = self
                        .find(&format!("1:{symbol}"))
                        .filter(|t| self.fresh(t))
                        .map(|t| t.price);
                    if let Some(card) = coin_card(
                        coin,
                        c,
                        direct,
                        price,
                        writable && self.spot_ticket_available(a, &symbol),
                    ) {
                        cards.push(card);
                    }
                }
                cards.extend(
                    positions
                        .filter(|r| is_spot(r))
                        .take((limit + 1).saturating_sub(cards.len()))
                        .map(|r| position_card(r, a, writable)),
                );
                if !local && !a.spot_loaded {
                    hint = "现货余额暂不可用，请刷新。";
                }
            }
            if all || wallets {
                for (owner, h) in self.funds.wallet_holdings(show_test) {
                    if cards.len() > limit {
                        break;
                    }
                    if view.current && !matches_coin(&self.selected, &h.name) {
                        continue;
                    }
                    let Some(qty) = h.quantity.parse::<D>().ok().filter(|q| *q > D::ZERO) else {
                        continue;
                    };
                    let mut fields = vec![];
                    field(&mut fields, "余额", Some(qty), None);
                    field(&mut fields, "参考价 (USD)", h.unit_price, None);
                    field(&mut fields, "估值 (USD)", h.usd, None);
                    let id = if h.id.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", chain::short(&h.id))
                    };
                    cards.push(TradeCard {
                        title: h.name.as_str().into(),
                        note: format!("链上资产 · {owner}{id}").into(),
                        fields: model(fields),
                        ..Default::default()
                    });
                }
                if hint.is_empty() {
                    if loading {
                        hint = "正在更新链上余额…";
                    } else if partial {
                        hint = "部分钱包余额或估值暂不可用。";
                    }
                }
            }
        }
        if stale && !(view.assets && view.holdings == 3) {
            hint = "账户数据已过期，请刷新。";
        } else if hint.is_empty() && cards.is_empty() {
            hint = if !view.assets {
                "暂无委托"
            } else if view.holdings == 1 {
                "暂无仓位"
            } else {
                "暂无符合条件的资产"
            };
        }
        feed.more = cards.len() > limit;
        cards.truncate(limit);
        // Preserve precision for small tokens and long decimal quantities on narrow screens.
        for card in &mut cards {
            card.wide_amounts = card
                .fields
                .iter()
                .any(|m| m.value.len() > 11 || m.sub.chars().count() > 14);
        }
        feed.cards = model(cards);
        feed.hint = hint.into();
        feed
    }

    pub(super) fn render_activity(&self, ui: &MainWindow, a: &Account) {
        let view = ui.get_trade_filter();
        let (loading, partial) = if view.assets && matches!(view.holdings, 0 | 3) {
            self.funds.wallet_status()
        } else {
            (false, false)
        };
        ui.set_trade_feed(self.activity_feed(a, view, ui.get_show_test(), loading, partial));
    }

    pub(super) fn activity_action(
        &mut self,
        ui: &MainWindow,
        action: &str,
        key: &str,
    ) -> Result<()> {
        ensure!(
            ui.get_page() == 1
                && ui.get_trade_picker() == 0
                && !ui.get_trade_tools_open()
                && self.prompt.is_none()
                && ui.get_dialog().is_empty()
                && ui
                    .get_trade_feed()
                    .cards
                    .iter()
                    .any(|r| r.op == action && r.key == key),
            "记录已更新"
        );
        if let Some(session) = &self.session {
            ensure!(
                session.mode == ui.get_mode()
                    && session.can_trade()
                    && !session.expired()
                    && self.account_at.is_some_and(|t| t.elapsed().as_secs() < 60),
                "请先刷新并确认账户状态"
            );
        } else {
            ensure!(ui.get_mode() == 0, "记录已更新");
        }
        match action {
            "activity-spot" => {
                ensure!(
                    self.spot_ticket_available(&self.account, key),
                    "请刷新现货持仓"
                );
                self.open_spot_ticket(ui, key);
                Ok(())
            }
            "activity-cancel" | "activity-manage" => {
                self.manage(ui, key, action == "activity-manage")
            }
            _ => bail!("未知操作"),
        }
    }
}

#[cfg(test)]
pub(super) fn exercise(
    d: &mut Desk,
    ui: &MainWindow,
    snap: &impl Fn(&str),
    tap: &impl Fn(f32, f32),
) {
    use slint::{platform, ComponentHandle, LogicalPosition, LogicalSize};
    platform::update_timers_and_animations();
    tap(356., 25.);
    assert!(ui.get_trade_tools_open());
    snap("trade-tools");
    tap(237., 538.);
    assert_eq!(ui.get_trade_tool_detail(), "资金划转");
    assert!(d.prompt.is_none());
    ui.invoke_navigate_back();
    assert!(ui.get_trade_tools_open() && ui.get_trade_tool_detail().is_empty());
    ui.invoke_navigate_back();
    assert!(!ui.get_trade_tools_open());
    super::tools::tests::exercise(d, ui, snap, tap);
    ui.set_trade_picker(1);
    snap("trade-orders-picker");
    platform::update_timers_and_animations();
    tap(125., 617.);
    assert_eq!(ui.get_trade_filter().orders, 2);
    assert_eq!(ui.get_trade_picker(), 0);
    ui.set_trade_filter(TradeFilter {
        assets: true,
        ..Default::default()
    });
    ui.set_trade_picker(2);
    snap("trade-assets-picker");
    ui.invoke_navigate_back();
    assert_eq!(ui.get_trade_picker(), 0);
    let mut a = d.local_account();
    a.coins.insert(
        "ETH".into(),
        CurrencyBalance {
            equity: Some(D::new(91, 4)),
            cash: Some(D::new(91, 4)),
            cost: Some(D::from(3000)),
            mark: Some(D::from(2000)),
            pnl: Some(D::new(-91, 1)),
            pnl_ratio: Some(D::new(-33333, 5)),
            ..Default::default()
        },
    );
    d.render_activity(ui, &a);
    assert_eq!(ui.get_trade_feed().cards.row_count(), 2);
    let scroll = |dy: f32| {
        platform::update_timers_and_animations();
        ui.window()
            .dispatch_event(platform::WindowEvent::PointerScrolled {
                position: LogicalPosition::new(120., 472.),
                delta_x: 0.,
                delta_y: dy,
            });
        platform::update_timers_and_animations();
    };
    ui.set_light(true);
    scroll(-1500.);
    snap("trade-assets");
    // Re-tapping the active tab opens its picker without leaving the ticket.
    tap(230., 354.);
    assert_eq!(ui.get_trade_picker(), 2);
    tap(124., 745.);
    assert_eq!(ui.get_trade_filter().holdings, 2);
    assert_eq!(ui.get_trade_picker(), 0);
    scroll(1500.);
    ui.set_light(false);
    ui.window().set_size(LogicalSize::new(320., 640.));
    scroll(-1500.);
    snap("trade-assets");
    scroll(1500.);
    ui.window().set_size(LogicalSize::new(390., 844.));
    let mut live = ui.get_trade_feed();
    let coin = CurrencyBalance {
        equity: Some(D::new(7358, 2)),
        cash: Some(D::new(7358, 2)),
        available: Some(D::new(7258, 2)),
        frozen: Some(D::ONE),
        usd: Some(D::new(7358, 2)),
        ..Default::default()
    };
    live.cards = model(vec![
        coin_card("USDC", &coin, true, None, true).unwrap(),
        coin_card("ETH", &a.coins["ETH"], true, Some(D::from(2000)), true).unwrap(),
    ]);
    ui.set_trade_feed(live);
    scroll(-1500.);
    snap("trade-coins");
    scroll(1500.);
    ui.window().set_size(LogicalSize::new(951., 669.));
    ui.set_right_inset(84.);
    ui.set_trade_picker(2);
    snap("trade-split");
    ui.invoke_navigate_back();
    ui.set_right_inset(0.);
    ui.window().set_size(LogicalSize::new(390., 844.));
    let feed = d.activity_feed(
        &a,
        TradeFilter {
            assets: true,
            current: true,
            ..Default::default()
        },
        false,
        false,
        false,
    );
    assert_eq!(feed.cards.row_count(), 1);
    assert_eq!(feed.cards.row_data(0).unwrap().title, "USDT");
    for i in 0..8 {
        a.coins.insert(
            format!("T{i}"),
            CurrencyBalance {
                cash: Some(D::new(7, 18)),
                ..Default::default()
            },
        );
    }
    let mut page = TradeFilter {
        assets: true,
        holdings: 2,
        ..Default::default()
    };
    let feed = d.activity_feed(&a, page.clone(), false, false, false);
    assert!(feed.more && feed.cards.row_count() == 6);
    assert!(feed.cards.row_data(1).unwrap().wide_amounts);
    page.extra = 1;
    let feed = d.activity_feed(&a, page, false, false, false);
    assert!(!feed.more && feed.cards.row_count() == 10);
    let old = d.book.pending.clone();
    for (id, market) in [(881, d.selected.clone()), (882, "1:BTC-USDT".into())] {
        d.book.pending.push(Order {
            id,
            market,
            qty: D::new(1, 2),
            long: true,
            leverage: 1,
            limit: Some(D::from(1500)),
            tp: Some(D::from(2300)),
            ..Default::default()
        });
    }
    ui.set_trade_filter(TradeFilter {
        current: true,
        orders: 3,
        ..Default::default()
    });
    d.render(ui);
    assert_eq!(ui.get_trade_feed().orders, 1);
    scroll(-1500.);
    snap("trade-orders");
    scroll(1500.);
    assert!(d.action(ui, "activity-cancel", "882").is_err());
    d.action(ui, "activity-cancel", "881").unwrap();
    assert_eq!(ui.get_dialog(), "撤销委托");
    d.action(ui, "dismiss", "").unwrap();
    assert_eq!(d.book.pending.len(), old.len() + 2);
    d.book.pending = old;
    ui.set_trade_filter(Default::default());
    d.render(ui);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn currency_fields_distinguish_zero_missing_and_dust() {
        assert_eq!(
            profit(Some(D::new(-1, 10)), None, "USD"),
            "-0.0000000001 USD"
        );
        let mut c = CurrencyBalance {
            equity: Some(D::ZERO),
            ..Default::default()
        };
        assert!(coin_card("ETH", &c, true, None, false).is_none());
        c.equity = Some(D::new(1, 12));
        c.frozen = Some(D::ZERO);
        let card = coin_card("ETH", &c, true, None, false).unwrap();
        assert_eq!(card.fields.row_count(), 2);
        assert_eq!(card.fields.row_data(0).unwrap().value, "0.000000000001");
        assert_eq!(card.fields.row_data(1).unwrap().value, "0");
        assert!(card.pnl.is_empty() && card.op.is_empty());
        c.usd = Some(D::ONE);
        c.pnl = Some(D::new(-24, 1));
        c.pnl_ratio = Some(D::new(-121, 3));
        let card = coin_card("ETH", &c, true, None, false).unwrap();
        assert_eq!(card.pnl, "-2.4 USD (-12.1%)");
        assert_eq!(card.fields.row_data(0).unwrap().sub, "≈ $1");
    }
    #[test]
    fn exact_products_and_order_types() {
        for key in ["0:BTC-USDT-SWAP", "1:BTC-USDT", "2:BTCUSDT", "3:BTC-USD"] {
            assert!(matches_coin(key, "BTC"));
            assert!(!matches_coin(key, "BT"));
            assert!(!matches_coin(key, "WBTC"));
        }
        assert!(matches_coin("0:BTC-USDT-SWAP", "USDT"));
        assert!(!matches_coin("4:BTC-USDT", "BTC"));
        for (kind, expected) in [
            ("limit", 1),
            ("market", 1),
            ("post_only", 2),
            ("fok", 2),
            ("ioc", 2),
            ("conditional", 3),
            ("move_order_stop", 4),
            ("trigger", 5),
        ] {
            let item = Item {
                order_type: kind.into(),
                ..Default::default()
            };
            assert!(order_matches(&item, 0));
            for group in 1..=5 {
                assert_eq!(order_matches(&item, group), expected == group);
            }
        }
    }
}
