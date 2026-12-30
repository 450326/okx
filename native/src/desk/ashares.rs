use super::*;
use market::{ashare, ASHARE};

pub(super) struct Scanner {
    cursor: ashare::Cursor,
    seen: HashSet<String>,
    ready: bool,
    due: Instant,
    loading: bool,
    retry: bool,
}
impl Scanner {
    pub(super) fn new(cached: bool) -> Self {
        Self {
            cursor: Default::default(),
            seen: HashSet::new(),
            ready: cached,
            due: Instant::now(),
            loading: false,
            retry: false,
        }
    }
}
impl Desk {
    // This cadence is independent of the 12 s index/selection/watchlist refresh and order processing.
    pub(super) fn scan_shares(&mut self, now: Instant) {
        let scan = &mut self.shares;
        if scan.loading || now < scan.due {
            return;
        }
        let cursor = scan.cursor;
        scan.loading = true;
        let sender = self.feed.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Update::Shares(ashare::batch(cursor)));
        });
    }
    pub(super) fn share_batch(
        &mut self,
        ui: &MainWindow,
        result: Result<ashare::Batch>,
    ) -> Result<()> {
        self.shares.loading = false;
        if let Ok(batch) = &result {
            self.mark_shares(&batch.ticks)?;
        }
        let scan = &mut self.shares;
        let Ok(batch) = result else {
            // Retry once at the same offset. If the fallback also remains down,
            // start a fresh pass at the primary without discarding cached quotes.
            if scan.retry {
                scan.cursor = ashare::Cursor::default();
                scan.seen.clear();
            }
            scan.retry = true;
            scan.due = Instant::now() + Duration::from_secs(20);
            return Ok(());
        };
        scan.retry = false;
        scan.due = Instant::now()
            + if scan.ready || batch.complete {
                Duration::from_secs(10)
            } else {
                Duration::from_millis(900)
            };
        scan.cursor = batch.next;
        if batch.restarted {
            scan.seen.clear()
        }
        if batch.ticks.iter().any(|t| t.key == self.selected) {
            self.received.insert(ASHARE, Instant::now());
        }
        scan.seen.extend(batch.ticks.iter().map(|t| t.key.clone()));
        let values = self.ticks.entry(ASHARE).or_default();
        ashare::merge(values, batch.ticks);
        if batch.complete {
            ashare::retain_round(values, &mut scan.seen);
            scan.ready = true;
            self.store.set("cache-5", values)?;
        }
        if ui.get_source() == ASHARE as i32
            && self.tick().is_none()
            && self.book.share_available(&self.selected, true).is_zero()
        {
            self.default_tick(ui);
        }
        Ok(())
    }
    pub(super) fn share_status(&self, ui: &MainWindow) {
        let count = self.ticks.get(&ASHARE).map_or(0, Vec::len);
        let fresh = self
            .received
            .get(&ASHARE)
            .is_some_and(|v| v.elapsed().as_secs() < 30);
        ui.set_connected(fresh);
        let state = if self.shares.retry {
            "分批重试中"
        } else if !self.shares.ready {
            "分批加载"
        } else if !fresh {
            "缓存"
        } else {
            "分批刷新"
        };
        let label = if self.share_contract(ui) {
            "A 股模拟合约"
        } else if self.share_enabled(ui) {
            "A 股模拟兑换"
        } else {
            "A 股只读行情"
        };
        let text = format!("{label} · 行情快照 · {state} {count}");
        if ui.get_status() != text {
            ui.set_status(text.into())
        }
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
pub(super) fn live_screen(d: &mut Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::{ComponentHandle, LogicalSize, Model};
    ui.window().set_size(LogicalSize::new(390., 844.));
    d.action(ui, "source", "5").unwrap();
    let refresh = |d: &mut Desk| {
        d.fetch(ASHARE);
        let update = d.updates.recv_timeout(Duration::from_secs(20)).unwrap();
        d.process(ui, update).unwrap();
        d.render(ui);
        assert!(ui.get_connected(), "{}", ui.get_status());
    };
    refresh(d);
    let started = Instant::now();
    let mut fast = Instant::now();
    for _ in 0..60 {
        if fast.elapsed() >= Duration::from_secs(12) {
            refresh(d);
            fast = Instant::now();
        }
        d.scan_shares(Instant::now());
        let next = d.updates.recv_timeout(Duration::from_secs(28)).unwrap();
        d.process(ui, next).unwrap();
        assert!(!d.shares.retry, "page retrieval failed");
        d.render(ui);
        if d.shares.ready {
            break;
        }
        std::thread::sleep(d.shares.due.saturating_duration_since(Instant::now()));
    }
    let all = &d.ticks[&ASHARE];
    let counts: Vec<_> = (1..=4)
        .map(|g| {
            all.iter()
                .filter(|t| ashare::group(t.symbol()) == Some(g))
                .count()
        })
        .collect();
    println!(
        "{} unique quotes, groups {counts:?} in {:?}",
        all.len(),
        started.elapsed()
    );
    assert!(d.shares.ready && all.len() > 5000 && counts.iter().all(|n| *n > 0));
    assert_eq!(
        all.len(),
        all.iter().map(|t| &t.key).collect::<HashSet<_>>().len()
    );
    assert!(all.iter().all(ashare::valid));
    assert_eq!(ui.get_rows().row_count(), all.len());
    let cached: Vec<Tick> = d.store.get("cache-5").unwrap().unwrap();
    assert_eq!(cached.len(), all.len());
    assert!(ui.get_status().contains("分批刷新"));
    snap("ashare-live-list");
    ui.set_search("600519".into());
    d.render(ui);
    let key = "5:sh600519";
    assert_eq!(ui.get_rows().row_data(0).unwrap().key, key);
    d.action(ui, "select", key).unwrap();
    refresh(d);
    d.fetch_detail(ui);
    for _ in 0..2 {
        let reply = d.updates.recv_timeout(Duration::from_secs(16)).unwrap();
        d.process(ui, reply).unwrap();
    }
    assert!(!d.bars.is_empty() && !ui.get_show_ticket());
    let news = crate::news::fetch(d.tick().unwrap(), true);
    d.process(ui, Update::News(d.news_request, key.into(), news))
        .unwrap();
    ui.set_search("".into());
    d.render(ui);
    println!(
        "{} levels, {} headlines",
        ui.get_levels().row_count(),
        ui.get_news_rows().row_count()
    );
    d.process(ui, Update::Rate(market::usd_cny())).unwrap();
    refresh(d);
    ui.set_share_amount("100".into());
    d.action(ui, "share-quote", "").unwrap();
    snap("ashare-live-chart");
    ui.set_desktop(true);
    ui.window().set_size(LogicalSize::new(1320., 820.));
    snap("ashare-live-swap");
    d.action(ui, "share-review", "").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert_eq!(d.book.free(), D::from(9900));
    d.action(ui, "share-side", "1").unwrap();
    d.action(ui, "share-cash", "1").unwrap();
    d.action(ui, "share-max", "").unwrap();
    d.action(ui, "share-quote", "").unwrap();
    d.action(ui, "share-review", "").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert!(d.book.positions.is_empty());
    println!(
        "USDC → SH600519x → USDT paper receipts {}",
        d.book.history.len()
    );
    d.action(ui, "share-product", "1").unwrap();
    d.action(ui, "order-unit", "1").unwrap();
    ui.set_gear("10".into());
    for direction in ["long", "short"] {
        refresh(d);
        ui.set_quantity("1".into());
        d.render(ui);
        d.action(ui, "order", direction).unwrap();
        d.action(ui, "confirm", "").unwrap();
        let position = &d.book.positions[0];
        assert_eq!(position.order.long, direction == "long");
        assert_eq!(share::underlying(&position.order.market), Some(key));
        assert_eq!(position.order.leverage, 10);
        assert!(position.margin > D::ZERO);
        snap(&format!("ashare-live-{direction}"));
        d.action(ui, "ticket-close", "").unwrap();
        d.action(ui, "position-all", "").unwrap();
        d.action(ui, "confirm", "").unwrap();
        d.confirm_after = Instant::now();
        d.action(ui, "confirm", "").unwrap();
        assert!(d.book.positions.is_empty());
    }
    assert_eq!(d.book.history.len(), 6);
    println!(
        "A-share · 10x long and short round trips, {} paper receipts",
        d.book.history.len()
    );
    ui.set_flash("".into());
    d.action(ui, "page", "0").unwrap();
    snap("ashare-live-desktop");
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
pub(super) fn exercise(d: &mut Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::{ComponentHandle, LogicalSize, Model};
    let set_size = |w, h| ui.window().set_size(LogicalSize::new(w, h));
    set_size(390., 844.);
    assert_eq!(ui.get_sources().row_count(), 6);
    d.action(ui, "market-preset", "0").unwrap();
    d.action(ui, "source", "5").unwrap();
    assert!(d.action(ui, "source", "6").is_err());
    let ticks: Vec<_> = [
        ("sh000001", "上证指数", 3553.67, -0.11, 5205.28),
        ("sz399001", "深证成指", 11679.12, 1.2, 4256.12),
        ("sz399006", "创业板指", 2210.59, -1.59, 3660.45),
        ("sh600519", "贵州茅台", 1528., -0.23, 42.49),
        ("sz000001", "平安银行", 12.08, 0.17, 10.53),
        ("bj920047", "诺思兰德", 9.87, 1.33, 0.16),
    ]
    .into_iter()
    .map(|(id, name, price, change, v)| Tick {
        key: format!("5:{id}"),
        label: name.into(),
        price: D::from_f64_retain(price).unwrap().round_dp(2),
        source: ASHARE,
        change,
        units: None,
        volume: v * 1e8,
    })
    .collect();
    d.on_markets(ui, ASHARE, ticks.clone()).unwrap();
    d.share_batch(
        ui,
        Ok(ashare::Batch {
            ticks,
            next: Default::default(),
            restarted: true,
            complete: true,
        }),
    )
    .unwrap();
    d.render(ui);
    assert_eq!(ui.get_rows().row_count(), 6);
    assert!(ui.get_status().contains("只读行情"));
    assert_eq!(
        d.store.get::<Vec<Tick>>("cache-5").unwrap().unwrap().len(),
        6
    );
    snap("ashare-list");
    set_size(320., 640.);
    snap("ashare-small");
    set_size(390., 844.);
    d.action(ui, "group", "4").unwrap();
    assert_eq!(ui.get_rows().row_count(), 1);
    assert!(!ui.get_no_classes());
    assert!(d.action(ui, "sort", "3").is_err());
    d.action(ui, "sort", "1").unwrap();
    d.action(ui, "group", "0").unwrap();
    for query in ["贵州", "sh600519", "600519"] {
        ui.set_search(query.into());
        d.render(ui);
        assert_eq!(ui.get_rows().row_count(), 1);
    }
    let key = "5:sh600519";
    d.action(ui, "star", key).unwrap();
    ui.set_only_stars(true);
    ui.set_search("".into());
    d.render(ui);
    assert_eq!(ui.get_rows().row_count(), 1);
    d.action(ui, "select", key).unwrap();
    assert_eq!(ui.get_page(), 1);
    assert!(ui.get_show_chart() && !ui.get_show_ticket());
    assert!(!d.fresh(d.tick().unwrap()));
    d.on_markets(ui, ASHARE, vec![d.find("5:sh000001").unwrap().clone()])
        .unwrap();
    assert!(
        !d.fresh(d.tick().unwrap()),
        "index-only refresh must not mark a stock fresh"
    );
    d.on_markets(ui, ASHARE, vec![d.tick().unwrap().clone()])
        .unwrap();
    assert!(d.fresh(d.tick().unwrap()));
    assert!(ui.get_change().contains("涨跌") && !ui.get_change().contains("24H"));
    for action in [
        "order",
        "leverage",
        "spot-side",
        "market-preset",
        "order-unit",
        "size",
        "pick",
        "tool-open",
        "activity-spot",
    ] {
        assert_eq!(
            d.action(ui, action, "long").unwrap_err().to_string(),
            market::READ_ONLY
        );
    }
    assert!(d.prompt.is_none());
    assert!(!ticket::supports_unit(5, 0));
    assert!((1..=3).all(|unit| ticket::supports_unit(5, unit)));
    assert_eq!(
        d.prepare(ui, true).unwrap_err().to_string(),
        market::READ_ONLY
    );
    let o = Order {
        market: key.into(),
        kind: Kind::Spot,
        long: true,
        qty: D::ONE,
        leverage: 1,
        ..Default::default()
    };
    assert!(d.book.place(o.clone(), D::ONE).is_err());
    assert!(d.book.mark(key, D::ONE).is_err());
    for op in [
        Operation::Open(o.clone()),
        Operation::Spot {
            order: o,
            sell: true,
        },
        Operation::Close(key.into(), None),
        Operation::Margin(key.into(), D::ONE),
        Operation::Cancel(key.into()),
        Operation::Stops(key.into(), None, None),
    ] {
        assert_eq!(
            d.execute(ui, op).unwrap_err().to_string(),
            market::READ_ONLY
        );
    }
    let period = ui.get_period();
    let bars = (0..88)
        .map(|i| {
            let open = 1528. + (i as f64 * 0.24).sin() * 3. + (i as f64 * 0.17).cos() * 1.5;
            let close = open + (i as f64 * 1.37).sin();
            Bar {
                ts: 1798432800 + i * 60,
                open,
                high: open.max(close) + 0.4,
                low: open.min(close) - 0.3,
                close,
                volume: (i * 39 % 101 + 10) as f64,
            }
        })
        .collect();
    d.process(ui, Update::Candles(key.into(), period, Ok(bars)))
        .unwrap();
    d.process(
        ui,
        Update::Depth(
            key.into(),
            Ok((0..5)
                .map(|i| {
                    (
                        format!("{:.2}", 1528. - i as f64 * 0.05),
                        (500 - i * 50).to_string(),
                        format!("{:.2}", 1528.10 + i as f64 * 0.1),
                        (200 + i * 30).to_string(),
                    )
                })
                .collect()),
        ),
    )
    .unwrap();
    d.render(ui);
    assert_eq!(ui.get_levels().row_count(), 5);
    share_swap::exercise(d, ui, snap);
    snap("ashare-chart");
    set_size(760., 670.);
    snap("ashare-unfolded");
    ui.set_desktop(true);
    set_size(1320., 820.);
    snap("ashare-desktop-chart");
    ui.set_only_stars(false);
    d.action(ui, "page", "0").unwrap();
    snap("ashare-desktop-list");
    d.action(ui, "select", "5:sh000001").unwrap();
    assert_eq!(ui.get_levels().row_count(), 0);
    assert!(!ui.get_show_ticket());
    assert!(!ui.get_share_enabled());
    assert!(d.action(ui, "share-quote", "").is_err());
    d.share_batch(ui, Err(anyhow::anyhow!("offline"))).unwrap();
    d.shares.seen.insert(key.to_owned());
    d.share_batch(ui, Err(anyhow::anyhow!("offline"))).unwrap();
    assert!(d.shares.seen.is_empty());
    d.render(ui);
    assert_eq!(ui.get_rows().row_count(), 6);
    assert!(ui.get_status().contains("重试"));
    snap("ashare-offline-index");
    d.action(ui, "star", key).unwrap();
    d.action(ui, "source", "0").unwrap();
    d.process(
        ui,
        Update::Prices(ASHARE, Err(anyhow::anyhow!("stale error"))),
    )
    .unwrap();
    d.process(
        ui,
        Update::Depth(key.into(), Err(anyhow::anyhow!("stale depth"))),
    )
    .unwrap();
    assert!(!ui.get_mainland() && ui.get_flash().is_empty());
    d.action(ui, "market-preset", "-1").unwrap();
    ui.set_desktop(false);
}
