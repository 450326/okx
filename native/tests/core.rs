use okx_native::{
    book::{number, Book, Kind, Order},
    market, session,
    store::Store,
};
use rust_decimal::Decimal as D;
use std::{fs, path::PathBuf};
fn d(v: &str) -> D {
    v.parse().unwrap()
}
fn long() -> Order {
    Order {
        market: "0:BTC-USDT-SWAP".into(),
        qty: D::ONE,
        long: true,
        leverage: 5,
        ..Default::default()
    }
}
#[test]
fn cash_identity_and_partial_close() {
    let mut b = Book::default();
    b.place(long(), d("100")).unwrap();
    assert_eq!(b.balance, d("9999.95"));
    assert_eq!(b.free(), d("9979.95"));
    b.mark("0:BTC-USDT-SWAP", d("110")).unwrap();
    assert_eq!(b.equity(), d("10009.95"));
    b.close(1, Some(d("0.4")), d("110"), "test").unwrap();
    assert_eq!(b.positions[0].margin, d("12"));
    assert_eq!(b.positions[0].order.qty, d("0.6"));
    b.close(1, None, d("110"), "test").unwrap();
    assert!(b.positions.is_empty());
    assert_eq!(b.balance, d("10009.895"));
    assert_eq!(
        b.balance,
        b.history.iter().fold(d("10000"), |sum, v| sum + v.change)
    );
}
#[test]
fn limit_freezes_once_and_releases_on_cancel() {
    let mut b = Book::default();
    let o = Order {
        limit: Some(d("99")),
        ..long()
    };
    b.place(o.clone(), d("100")).unwrap();
    assert_eq!(b.frozen(), d("19.8495"));
    b.cancel(1).unwrap();
    assert!(b.cancel(1).is_err());
    assert_eq!(b.free(), d("10000"));
    b.place(o, d("100")).unwrap();
    b.mark("0:BTC-USDT-SWAP", d("99")).unwrap();
    assert!(b.pending.is_empty());
    assert_eq!(b.fees, d("0.0198"));
    assert_eq!(b.positions.len(), 1);
}
#[test]
fn rejects_invalid_price_quantity_and_leverage() {
    for v in ["0", "-1", "NaN", "0.0000000000001", "1234567890000"] {
        assert!(number(v).is_err());
    }
    for o in [
        Order {
            leverage: 51,
            ..long()
        },
        Order {
            qty: d("5000"),
            ..long()
        },
        Order {
            sl: Some(d("105")),
            ..long()
        },
    ] {
        let mut b = Book::default();
        assert!(b.place(o, d("100")).is_err());
        assert!(b.history.is_empty());
    }
}
#[test]
fn one_way_margin_and_stops() {
    let mut b = Book::default();
    let o = Order {
        long: false,
        tp: Some(d("90")),
        sl: Some(d("108")),
        ..long()
    };
    b.place(o, d("100")).unwrap();
    assert!(b.place(long(), d("100")).is_err());
    b.add_margin(1, d("10")).unwrap();
    assert_eq!(b.used(), d("30"));
    b.mark("0:BTC-USDT-SWAP", d("89")).unwrap();
    assert!(b.positions.is_empty());
    assert_eq!(b.realized, d("11"));
    let mut b = Book::default();
    b.place(
        Order {
            sl: Some(d("94")),
            ..long()
        },
        d("100"),
    )
    .unwrap();
    b.mark("0:BTC-USDT-SWAP", d("92")).unwrap();
    assert!(b.history.last().unwrap().note.contains("止损"));
}
#[test]
fn isolated_liquidation_protects_remaining_cash() {
    let mut b = Book::default();
    b.place(long(), d("100")).unwrap();
    b.mark("0:BTC-USDT-SWAP", d("1")).unwrap();
    assert!(b.positions.is_empty());
    assert_eq!(b.free(), d("9979.95"));
}
#[test]
fn spot_and_event_orders_use_full_cost() {
    for kind in [Kind::Spot, Kind::Event] {
        let mut b = Book::default();
        let o = Order {
            kind,
            leverage: 1,
            qty: d("10"),
            ..long()
        };
        b.place(o, d("0.5")).unwrap();
        assert_eq!(b.used(), d("5"));
        b.close(1, None, d("0.6"), "sell").unwrap();
        assert_eq!(b.realized, d("1"));
    }
}
#[test]
fn private_urls_are_https_only() {
    assert_eq!(
        session::base("https://test.invalid/api/v1/").unwrap(),
        "https://test.invalid/api/v1"
    );
    for url in [
        "http://test.invalid",
        "https://name:pw@host.invalid",
        "https://host.invalid?a=2",
        "bad",
    ] {
        assert!(session::base(url).is_err());
    }
}
fn temp() -> PathBuf {
    std::env::temp_dir().join(format!(
        "okx-test-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ))
}
#[test]
fn storage_reopens_snapshot_and_blocks_duplicate_intents() {
    let dir = temp();
    {
        let mut store = Store::open(&dir).unwrap();
        let mut b = Book::default();
        b.place(long(), d("100")).unwrap();
        store.set("book", &b).unwrap();
        store.reserve("abc", "BTC").unwrap();
        assert!(store.reserve("def", "BTC").is_err());
        store.finish("abc", "ack").unwrap();
        assert!(store.unresolved().unwrap().is_empty());
        store.snapshot(true).unwrap();
    }
    let archive = fs::read_dir(dir.join("snapshots"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let restored = dir.join("restored");
    fs::create_dir(&restored).unwrap();
    fs::copy(archive, restored.join("native-v1.sqlite3")).unwrap();
    for root in [&dir, &restored] {
        let store = Store::open(root).unwrap();
        let b = store.get::<Book>("book").unwrap().unwrap();
        assert_eq!(b.balance, d("9999.95"));
        assert_eq!(b.positions.len(), 1);
    }
    fs::remove_dir_all(dir).unwrap();
}
#[test]
#[ignore = "public network smoke test, no credentials"]
fn public_feeds() {
    let mut handles = vec![];
    for src in 0..5 {
        handles.push(std::thread::spawn(move || -> anyhow::Result<()> {
            let ticks = market::quotes(src)?;
            let t = ticks
                .iter()
                .find(|t| t.label.starts_with("BTC/"))
                .unwrap_or(&ticks[0]);
            let bars = market::candles(t, 1)?;
            let depth = market::depth(t)?;
            println!(
                "{}: {} instruments, {} bars, {} levels",
                market::SOURCES[src],
                ticks.len(),
                bars.len(),
                depth.len()
            );
            assert!(bars.windows(2).all(|v| v[0].ts < v[1].ts));
            Ok(())
        }));
    }
    let failures: Vec<_> = handles
        .into_iter()
        .enumerate()
        .filter_map(|(i, h)| h.join().unwrap().err().map(|e| (i, e)))
        .collect();
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn restore_only_replaces_simulation_and_rejects_broken_files() {
    let dir = temp();
    {
        let mut store = Store::open(&dir).unwrap();
        let mut b = Book::default();
        b.place(long(), d("100")).unwrap();
        store.set("book", &b).unwrap();
        store.snapshot(true).unwrap();
        let file = store.snapshots().unwrap().remove(0);
        store.set("book", &Book::default()).unwrap();
        store.reserve("test-id", "BTC").unwrap();
        store.set("light", &true).unwrap();
        let bad = dir.join("snapshots/native-20000101000000000.db");
        fs::write(&bad, b"invalid").unwrap();
        assert!(store.restore(&bad).is_err());
        assert!(store
            .get::<Book>("book")
            .unwrap()
            .unwrap()
            .positions
            .is_empty());
        std::thread::sleep(std::time::Duration::from_millis(3));
        assert_eq!(store.restore(&file).unwrap().positions.len(), 1);
        assert_eq!(store.unresolved().unwrap()[0].0, "test-id");
        assert_eq!(store.get::<bool>("light").unwrap(), Some(true));
        let backup = store.snapshots().unwrap().remove(0);
        assert!(store.preview(&backup).unwrap().positions.is_empty());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn paper_leverage_tiers_are_opt_in_and_survive_restart() {
    let dir = temp();
    for multiple in [100, 500, 1000, 2000] {
        let mut book = Book::default();
        let mut order = Order {
            leverage: multiple,
            ..long()
        };
        assert!(book.place(order.clone(), d("2000")).is_err());
        order.high_leverage = true;
        book.place(order, d("2000")).unwrap();
        assert_eq!(book.used(), d("2000") / D::from(multiple));
        book.mark("0:BTC-USDT-SWAP", d("2000")).unwrap();
        assert_eq!(book.positions.len(), 1);
        Store::open(&dir).unwrap().set("book", &book).unwrap();
        let mut copy = Store::open(&dir)
            .unwrap()
            .get::<Book>("book")
            .unwrap()
            .unwrap();
        assert_eq!(copy.positions[0].order.leverage, multiple);
        copy.mark("0:BTC-USDT-SWAP", d("1980")).unwrap();
        assert!(copy.positions.is_empty());
    }
    for multiple in [0, 51, 99, 101, 499, 1500, 2001] {
        assert!(!Order {
            leverage: multiple,
            high_leverage: true,
            ..long()
        }
        .valid_leverage());
    }
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn language_tables_cover_all_ui_languages() {
    use okx_native::language::translate;
    let tsv = include_str!("../ui/messages.tsv");
    let mut keys = std::collections::HashSet::new();
    for line in tsv.lines() {
        let columns: Vec<_> = line.split('\t').collect();
        assert_eq!(columns.len(), 4);
        assert!(keys.insert(columns[0]));
        for i in 0..4 {
            assert!(!columns[i].is_empty());
            assert_eq!(translate(columns[0], i as i32), columns[i]);
        }
    }
    assert_eq!(
        translate("OKX 永续   /   实时推送   ·   12:34:56", 1),
        "OKX perp   /   Live   ·   12:34:56"
    );
}

#[test]
fn equity_samples_are_bounded_and_backwards_compatible() {
    let mut obj = serde_json::to_value(Book::default()).unwrap();
    obj.as_object_mut().unwrap().remove("equity_samples");
    let mut b: Book = serde_json::from_value(obj).unwrap();
    assert!(b.equity_samples.is_empty());
    for n in 0..=400 * 24 {
        b.sample_equity(n * 3600);
    }
    let end = 400 * 86400;
    b.balance = d("7999");
    b.sample_equity(end);
    b.sample_equity(end - 5);
    assert_eq!(b.equity_samples.last(), Some(&(end, d("7999"))));
    assert!(b.equity_samples.first().unwrap().0 >= end - 365 * 86400);
    assert!(b.equity_samples.len() < 1100);
    assert!(b.equity_samples.windows(2).all(|w| w[0].0 < w[1].0));
}
