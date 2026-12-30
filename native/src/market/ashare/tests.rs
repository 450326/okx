use super::*;
use serde_json::json;
#[test]
fn exchanges_and_invalid_ticks() {
    for (symbol, sec) in [
        ("sh600519", "1.600519"),
        ("sz000001", "0.000001"),
        ("sh000001", "1.000001"),
        ("bj430047", "0.430047"),
        ("bj920047", "0.920047"),
    ] {
        assert_eq!(secid(symbol).unwrap(), sec);
    }
    for bad in ["sh600519&", "SH600519", "sh920047", "sz00001", "sh测试"] {
        assert!(secid(bad).is_err())
    }
    let mut row =
        json!({"f2":1528,"f3":-0.23,"f6":4248801419.0,"f12":"600519","f13":1,"f14":"贵州茅台"});
    let t = em_tick(&row).unwrap();
    assert_eq!(t.key, "5:sh600519");
    assert_eq!(t.kind(), crate::book::Kind::Spot);
    assert_eq!(t.change, -0.23);
    for value in [json!("-"), json!(0), json!(-1)] {
        row["f2"] = value;
        assert!(em_tick(&row).is_none())
    }
    let sina = json!({"symbol":"bj920047","name":"诺思兰德","trade":"9.87","changepercent":1.33,"amount":16615101});
    assert_eq!(sina_tick(&sina).unwrap().key, "5:bj920047");
    assert!(tick("sz000001", "平安银行", "2", 1., "NaN").is_none());
}
#[test]
fn fallback_only_requests_missing_and_preserves_name() {
    let primary = tick("sz000001", "平安银行", "12", 0., "456").unwrap();
    let mut rows = with_fallback(
        &["sz000001", "sh600519", "sh000001"],
        Ok(vec![primary.clone()]),
        |feed, ids| {
            let mut f = vec!["0"; 38];
            f[3] = "102";
            if feed == Feed::Tencent {
                assert_eq!(ids, ["sh600519", "sh000001"]);
                f[2] = "600519";
                f[32] = "2";
                f[35] = "102/123/4567";
                Ok(format!("v_sh600519=\"{}\";", f.join("~")))
            } else {
                assert_eq!(ids, ["sh000001"]);
                f[2] = "100";
                f[9] = "9876";
                Ok(format!("var hq_str_sh000001=\"{}\";", f.join(",")))
            }
        },
    )
    .unwrap();
    assert_eq!(rows[1].volume, 4567.);
    assert_eq!(rows[2].label, "上证指数");
    assert!((rows[2].change - 2.).abs() < 1e-6);
    let mut old = vec![tick("sh600519", "贵州茅台", "101", 0., "3000").unwrap()];
    merge(&mut old, std::mem::take(&mut rows));
    assert_eq!(old.len(), 3);
    assert_eq!(group(old[0].symbol()), Some(1));
    assert!(old
        .iter()
        .any(|t| t.label == "贵州茅台" && t.price == D::from(102)));
    assert!(with_fallback(&["sh000001"], Ok(vec![]), |_, _| bail!("offline")).is_err());
}
#[test]
fn short_pages_must_match_the_exchange_count() {
    assert_eq!(check_page(54, 100, 5584).ok(), Some(false));
    assert_eq!(check_page(55, 84, 5584).ok(), Some(true));
    assert_eq!(check_page(55, 0, 5500).ok(), Some(true));
    assert!(check_page(55, 0, 5584).is_err());
    assert!(check_page(1, 17, 5584).is_err());
    assert!(check_page(70, 0, 5584).is_err());
    assert!(check_page(0, 0, 0).is_err());
}
#[test]
fn fallback_restarts_pagination_without_mixing_offsets() {
    let mut requests = vec![];
    let result = read_batch(
        Cursor {
            page: 12,
            sina: false,
        },
        |c| {
            requests.push((c.page, c.sina));
            if !c.sina {
                bail!("timeout")
            }
            Ok((vec![], c.page == 1))
        },
        || {},
    )
    .unwrap();
    assert_eq!(requests, [(12, false), (0, true), (1, true)]);
    assert!(result.complete && result.restarted);
}
#[test]
#[ignore = "public A-share quotes, order book and chart network smoke test"]
fn live() {
    let list = priority("5:sh600519", &["5:sz000001".into(), "5:bj920047".into()]).unwrap();
    println!("priority {}", list.len());
    for symbol in ["sh600519", "sh000001", "sz000001", "bj920047"] {
        assert!(list.iter().any(|t| t.symbol() == symbol));
        let levels = depth(symbol);
        println!("{symbol} {} levels", levels.len());
        if symbol == "sh600519" {
            assert!(!levels.is_empty())
        }
        for p in if symbol == "sh600519" { 0..7 } else { 6..7 } {
            let bars = candles(symbol, p).unwrap();
            println!("{symbol} {} {} bars", crate::market::BARS[p], bars.len());
            assert!(bars.windows(2).all(|pair| pair[1].ts > pair[0].ts));
        }
    }
}
#[test]
#[ignore = "public A-share news feeds"]
fn live_news() {
    let t = tick("sh600519", "贵州茅台", "100", 0., "1000").unwrap();
    let (provider, articles) = crate::news::fetch(&t, true).unwrap();
    println!("{provider} {} articles", articles.len());
    assert!(!articles.is_empty());
}
