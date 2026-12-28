use super::*;
use slint::{platform, ComponentHandle, LogicalSize, Model};

fn candles() -> Vec<Bar> {
    (0..96)
        .map(|i| {
            let open = 2000. + 80. * (i as f64 / 5.).sin();
            let close = 2000. + 80. * ((i + 1) as f64 / 5.).sin();
            Bar {
                ts: 1_735_689_600 + 300 * i,
                open,
                close,
                high: open.max(close) + 2.,
                low: open.min(close) - 3.,
                volume: 100.,
            }
        })
        .collect()
}

#[test]
fn profit_is_net_of_both_fees_and_never_an_order() {
    let calc = |long| analytics::calculator(long, "100", "110", "1", "10").unwrap();
    let rows = calc(true);
    assert_eq!(rows[1].value, "10");
    assert_eq!(rows[2].value, "0.105");
    assert_eq!(rows[3].value, "9.895");
    assert_eq!(calc(false)[3].value, "-10.105");
    for bad in ["0", "1.5", "2001"] {
        assert!(analytics::calculator(true, "100", "110", "1", bad).is_err());
    }
    assert!(analytics::calculator(true, "0", "110", "1", "5").is_err());
}

#[test]
fn strategies_ignore_forming_candles_and_invalid_data() {
    let mut bars = candles();
    let t = bars[95].ts + 299;
    let closed = analytics::closed(&bars, 1, t).unwrap();
    assert_eq!(closed.len(), 95);
    for strategy in 0..3 {
        let report = analytics::backtest(closed, strategy).unwrap();
        assert_eq!(report[0].value, "95");
        assert!(report[1].value.parse::<u32>().unwrap() > 0);
    }
    assert!(analytics::closed(&bars[..29], 1, t).is_err());
    assert!(analytics::backtest(closed, 3).is_err());
    bars[95].close = f64::NAN;
    assert!(analytics::closed(&bars, 1, t).is_ok());
    assert!(analytics::closed(&bars, 1, t + 1).is_err());
    bars[20].ts = bars[19].ts;
    assert!(analytics::closed(&bars, 1, t).is_err());
}

#[test]
fn funding_is_separate_and_never_spends_reserved_margin() {
    let mut b = Book::default();
    b.balance = D::from(100);
    b.place(
        Order {
            market: "0:BTC-USDT-SWAP".into(),
            long: true,
            qty: D::ONE,
            limit: Some(90.into()),
            leverage: 1,
            ..Default::default()
        },
        100.into(),
    )
    .unwrap();
    assert!(b.transfer(D::from(11), false).is_err());
    assert!(b.transfer(D::new(1, 9), false).is_err());
    let free = b.free();
    b.transfer(free, false).unwrap();
    assert!(b.free().is_zero());
    assert_eq!(b.funding, free);
    assert_eq!(b.funding + b.balance, D::from(100));
    let restored: Book = serde_json::from_value(serde_json::to_value(&b).unwrap()).unwrap();
    assert_eq!(restored.funding, free);
    assert!(b.transfer(free + D::ONE, true).is_err());
    b.transfer(free, true).unwrap();
    assert_eq!(b.balance, D::from(100));
    assert!(serde_json::to_value(&b).unwrap().get("funding").is_none());
}

// Replay actual Slint clicks in the outer test's isolated desk and store.
pub(in crate::desk) fn exercise(
    d: &mut Desk,
    ui: &MainWindow,
    snap: &impl Fn(&str),
    tap: &impl Fn(f32, f32),
) {
    let book = d.book.clone();
    let old_bars = std::mem::replace(&mut d.bars, candles());
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let recorded = actions.clone();
    ui.on_action(move |op, arg| {
        if op.starts_with("tool-") {
            recorded
                .borrow_mut()
                .push((op.to_string(), arg.to_string()));
        }
    });
    let dispatch = |d: &mut Desk, op: &str, arg: &str| {
        let (key, value) = actions.borrow_mut().pop().expect("tool click");
        assert_eq!((key.as_str(), value.as_str()), (op, arg));
        d.action(ui, &key, &value).unwrap();
    };
    let open = |d: &mut Desk, x, y, title: &str| {
        platform::update_timers_and_animations();
        tap(356., 25.);
        assert!(ui.get_trade_tools_open(), "{title}");
        tap(x, y);
        assert_eq!(ui.get_trade_tool_detail(), title);
        dispatch(d, "tool-open", title);
        assert!(
            ui.get_tool_message().is_empty(),
            "{title} {}",
            ui.get_tool_message()
        );
    };
    let back = || {
        ui.invoke_navigate_back();
        assert!(ui.get_trade_tools_open() && ui.get_trade_tool_detail().is_empty());
        ui.invoke_navigate_back();
        assert!(!ui.get_trade_tools_open());
    };
    let approve = |d: &mut Desk| {
        assert!(
            matches!(d.prompt, Some(Prompt::Utility(_))),
            "{}",
            ui.get_tool_message()
        );
        platform::update_timers_and_animations();
        assert!(d.action(ui, "confirm", "").is_err());
        d.confirm_after = Instant::now();
        d.action(ui, "confirm", "").unwrap();
        assert!(d.action(ui, "confirm", "").is_err());
    };
    open(d, 150., 538., "计算器");
    ui.set_tool_exit("2100".into());
    ui.set_tool_amount("0.1".into());
    platform::update_timers_and_animations();
    tap(192., 804.);
    dispatch(d, "tool-apply", "");
    assert_eq!(ui.get_tool_view().rows.row_count(), 5);
    snap("tool-calculator");
    for (w, h) in [(320., 568.), (951., 669.), (1400., 900.), (390., 844.)] {
        ui.set_desktop(w == 1400.);
        ui.window().set_size(LogicalSize::new(w, h));
        snap("tool-size");
    }
    back();

    open(d, 237., 538., "资金划转");
    d.action(ui, "tool-max", "").unwrap();
    assert_eq!(ui.get_tool_amount(), "100");
    ui.set_tool_amount("101".into());
    assert!(d.tool_action(ui, "apply", "").is_err());
    assert!(d.prompt.is_none());
    ui.set_tool_amount("5".into());
    d.tool_action(ui, "apply", "").unwrap();
    platform::update_timers_and_animations();
    d.confirm_at = Instant::now() - Duration::from_secs(31);
    d.confirm_after = Instant::now();
    assert!(d.action(ui, "confirm", "").is_err());
    assert!(d.prompt.is_none() && d.book.funding.is_zero());
    ui.set_flash("".into());
    open(d, 237., 538., "资金划转");
    d.tool_action(ui, "reverse", "").unwrap();
    assert!(d.tools.catalog.from.is_empty());
    d.tool_action(ui, "reverse", "").unwrap();
    d.tool_action(ui, "pick", "1").unwrap();
    d.tool_action(ui, "select", "0").unwrap();
    ui.set_tool_amount("25".into());
    snap("tool-transfer");
    tap(192., 804.);
    dispatch(d, "tool-apply", "");
    assert_eq!(d.book.balance, D::from(100));
    approve(d);
    assert_eq!((d.book.funding, d.book.balance), (25.into(), 75.into()));
    open(d, 237., 538., "资金划转");
    d.action(ui, "tool-max", "").unwrap();
    assert_eq!(ui.get_tool_amount(), "25");
    d.action(ui, "tool-apply", "").unwrap();
    approve(d);
    assert_eq!((d.book.funding, d.book.balance), (D::ZERO, 100.into()));

    let spot = Tick {
        key: "1:ETH-USDT".into(),
        label: "ETH/USDT".into(),
        price: 100.into(),
        source: 1,
        ..d.tick().unwrap().clone()
    };
    d.book
        .place(
            Order {
                market: spot.key.clone(),
                long: true,
                qty: D::new(1, 2),
                leverage: 1,
                kind: Kind::Spot,
                ..Default::default()
            },
            spot.price,
        )
        .unwrap();
    let old = d.ticks.insert(1, vec![spot]);
    let received = d.received.insert(1, Instant::now());
    open(d, 65., 614., "小额兑换");
    assert_eq!(d.tools.catalog.from.len(), 1);
    snap("tool-convert");
    d.action(ui, "tool-apply", "").unwrap();
    approve(d);
    assert!(d.book.positions.is_empty());
    assert_eq!(d.book.balance, D::new(99999, 3));
    d.ticks.remove(&1);
    d.received.remove(&1);
    if let Some(v) = old {
        d.ticks.insert(1, v);
    }
    if let Some(v) = received {
        d.received.insert(1, v);
    }
    d.persist(book).unwrap();

    open(d, 150., 614., "一键还债");
    assert!(ui.get_tool_view().button.is_empty());
    assert!(d.tool_action(ui, "apply", "").is_err());
    back();
    open(d, 237., 690., "精选策略");
    for i in ["0", "1", "2"] {
        d.tool_action(ui, "option", i).unwrap();
        assert!(ui.get_tool_view().rows.row_count() >= 4);
    }
    snap("tool-backtest");
    back();
    open(d, 65., 767., "合约分析");
    assert!(ui.get_tool_view().rows.row_count() >= 8);
    d.bars.pop();
    d.refresh_tool_bars(ui);
    snap("tool-analysis");
    back();
    d.bars = old_bars;
    d.received.insert(0, Instant::now());
    open(d, 150., 767., "预警");
    ui.set_tool_amount("2100".into());
    d.tool_action(ui, "apply", "").unwrap();
    ui.set_tool_amount("2100".into());
    assert!(d.tool_action(ui, "apply", "").is_err());
    assert!(d.tools.watching(0));
    let market = d.selected.clone();
    d.check_alerts(ui, [("1:BTC-USDT", 2100.into()), (&market, 2099.into())]);
    assert!(d.tools.watching(0));
    d.check_alerts(ui, [(&market[..], 2100.into()), (&market[..], 2000.into())]);
    assert!(!d.tools.watching(0));
    let alert = Tools::load(&d.store).unwrap().alerts.remove(0);
    assert_eq!(alert.hit.unwrap().1, D::from(2100));
    snap("tool-alert");
    d.tool_action(ui, "remove", &alert.id).unwrap();
    assert!(Tools::load(&d.store).unwrap().alerts.is_empty());
    d.tool_action(ui, "option", "1").unwrap();
    ui.set_tool_amount("1900".into());
    d.tool_action(ui, "apply", "").unwrap();
    d.check_alerts(ui, [(&market[..], 1899.into())]);
    let alert = d.tools.alerts[0].clone();
    assert_eq!(alert.hit.unwrap().1, D::from(1899));
    d.tool_action(ui, "remove", &alert.id).unwrap();
    back();

    open(d, 237., 614., "合约冷静期");
    d.tool_action(ui, "option", "1").unwrap();
    snap("tool-pause");
    d.tool_action(ui, "apply", "").unwrap();
    assert!(d.ensure_open_allowed().is_ok());
    approve(d);
    assert!(d.ensure_open_allowed().is_err());
    assert!(Tools::load(&d.store).unwrap().until >= now() + 14390);
    assert!(d.action(ui, "order", "long").is_err());
    assert!(d.prompt.is_none());
    assert!(d
        .execute(
            ui,
            Operation::Open(Order {
                market: d.selected.clone(),
                kind: Kind::Swap,
                qty: D::new(1, 3),
                leverage: 5,
                long: true,
                ..Default::default()
            })
        )
        .unwrap_err()
        .to_string()
        .contains("冷静期"));
    d.store.set(PAUSE, &0i64).unwrap();
    d.tools = Tools::load(&d.store).unwrap();
    d.pump_tools(ui);
    d.received.insert(0, Instant::now());
    ui.set_flash("".into());
    ui.on_action(|_, _| {});
    d.render(ui);
    // Drain the dialog-close callback before the next picker opens.
    platform::update_timers_and_animations();
}
