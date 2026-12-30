use super::{valid_price, Product, Quote, Venue, D};
use crate::{
    book::now,
    market::{client, dec, s},
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::{Datelike, NaiveDate, Weekday};
use serde_json::Value as V;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
};
use zeroize::Zeroizing;

const API: &str = "https://api.massive.com";
const ERROR: &str = "行情格式不匹配";
const NO_QUOTES: &str = "没有有效报价，请检查品种、行情时间或数据权限";

pub(super) fn get(url: &str, key: Option<&str>) -> Result<V> {
    static HTTP: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let mut req = HTTP
        .get_or_init(client)
        .get(url)
        .set("User-Agent", "Mozilla/5.0 OKX-AI-Agent")
        .set("Accept", "application/json");
    if url.starts_with("https://push2.eastmoney.com/")
        || url.starts_with("https://push2his.eastmoney.com/")
    {
        req = req.set("Referer", "https://quote.eastmoney.com/");
    }
    if let Some(k) = key {
        ensure!(
            url.starts_with("https://api.massive.com/")
                && (8..=256).contains(&k.len())
                && k.bytes().all(|b| b.is_ascii_graphic()),
            "请填写有效的 Massive API Key"
        );
        req = req.set("Authorization", &format!("Bearer {k}"));
    }
    let res = match req.call() {
        Ok(r) if r.status() == 200 => r,
        Err(ureq::Error::Status(401, _)) => bail!("数据商密钥无效"),
        Err(ureq::Error::Status(403, _)) => bail!("数据商拒绝访问，请检查权限"),
        Err(ureq::Error::Status(429, _)) => bail!("行情请求频繁，请稍后重试"),
        _ => bail!("无法获取行情，请检查网络或稍后重试"),
    };
    let mut buf = Vec::new();
    const MAX: u64 = 16 * 1024 * 1024;
    res.into_reader()
        .take(MAX + 1)
        .read_to_end(&mut buf)
        .map_err(|_| anyhow!("行情接收失败"))?;
    ensure!(buf.len() <= MAX as usize, "行情数据过大");
    serde_json::from_slice(&buf).context(ERROR)
}
fn rows(v: &V) -> Result<&Vec<V>> {
    v.as_array().context(ERROR)
}
fn ms(v: &V) -> i64 {
    v.as_i64().unwrap_or_default() / 1000
}
fn ns(v: &V) -> i64 {
    v.as_i64().unwrap_or_default() / 1_000_000_000
}
pub(super) fn price(v: &V) -> D {
    let val = dec(v);
    if val.is_zero() {
        D::from_scientific(&s(v)).unwrap_or_default().round_dp(12)
    } else {
        val.round_dp(12)
    }
}
fn deribit(specs: &V, marks: &V, options: bool) -> Result<Vec<Quote>> {
    let by_name: HashMap<_, _> = rows(&marks["result"])?
        .iter()
        .map(|q| (s(&q["instrument_name"]), q))
        .collect();
    Ok(rows(&specs["result"])?
        .iter()
        .filter_map(|d| {
            if d["is_active"] != true
                || d["state"] != "open"
                || d["instrument_type"] != "linear"
                || d["settlement_currency"] != "USDC"
                || d["quote_currency"] != "USDC"
                || d["settlement_period"] == "perpetual"
            {
                return None;
            }
            let product = match (options, d["kind"].as_str()?, d["option_type"].as_str()) {
                (true, "option", Some("call")) => Product::Call,
                (true, "option", Some("put")) => Product::Put,
                (false, "future", _) => Product::Future,
                _ => return None,
            };
            let symbol = s(&d["instrument_name"]);
            let q = by_name.get(&symbol)?;
            let face = price(&d["contract_size"]);
            if price(&d["min_trade_amount"]) > face {
                return None;
            }
            Some(Quote {
                venue: Venue::Deribit,
                symbol,
                root: s(&d["base_currency"]),
                product,
                strike: price(&d["strike"]),
                expiry: ms(&d["expiration_timestamp"]),
                face,
                price: price(&q["mark_price"]),
                at: ms(&q["creation_timestamp"]),
                fx: D::ONE,
            })
        })
        .collect())
}
// Local cutoffs, not an exchange holiday or physical delivery calendar.
pub(super) fn third(year: i32, month: u32, weekday: Weekday) -> Option<NaiveDate> {
    (15..=21)
        .filter_map(|day| NaiveDate::from_ymd_opt(year, month, day))
        .find(|d| d.weekday() == weekday)
}
fn stamp(day: NaiveDate, h: u32, m: u32) -> i64 {
    day.and_hms_opt(h, m, 0).unwrap().and_utc().timestamp()
}
pub(super) fn tw_face(root: &str, product: Product) -> Option<D> {
    Some(D::from(match (root, product) {
        ("TX", Product::Future) => 200,
        ("MTX", Product::Future) => 50,
        ("TMF", Product::Future) => 10,
        ("TXO", Product::Call | Product::Put) => 50,
        _ => return None,
    }))
}
fn taifex(data: &V, fx: &V, t: i64) -> Result<Vec<Quote>> {
    let rate = price(&fx["rates"]["TWD"]);
    ensure!(
        fx["result"] == "success"
            && fx["base_code"] == "USD"
            && fx["time_last_update_unix"]
                .as_i64()
                .is_some_and(|at| (t - 604800..=t + 60).contains(&at))
            && valid_price(rate),
        "台币汇率不可用"
    );
    Ok(rows(data)?
        .iter()
        .filter_map(|q| {
            if q["TradingSession"] != "一般"
                || q["TradingHalt"]
                    .as_str()
                    .is_some_and(|v| !v.is_empty() && v != "N")
            {
                return None;
            }
            let root = s(&q["Contract"]);
            let (product, side) = match q["CallPut"].as_str() {
                Some("買權") => (Product::Call, "C"),
                Some("賣權") => (Product::Put, "P"),
                None => (Product::Future, ""),
                _ => return None,
            };
            let face = tw_face(&root, product)?;
            let month = q["ContractMonth(Week)"].as_str()?;
            if month.len() != 6 || !month.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let day = third(
                month[..4].parse().ok()?,
                month[4..].parse().ok()?,
                Weekday::Wed,
            )?;
            let date = NaiveDate::parse_from_str(q["Date"].as_str()?, "%Y%m%d").ok()?;
            let strike = price(&q["StrikePrice"]);
            let symbol = if side.is_empty() {
                format!("{root}-{month}")
            } else {
                format!("{root}-{month}-{}-{side}", strike.normalize())
            };
            Some(Quote {
                venue: Venue::Taifex,
                root,
                symbol,
                product,
                strike,
                face,
                price: price(&q["SettlementPrice"]),
                fx: rate,
                at: stamp(date, 5, 30),
                expiry: stamp(day, 5, 30),
            })
        })
        .collect())
}
pub(super) fn us_face(root: &str) -> Option<D> {
    if root == "MYM" {
        return Some(D::new(5, 1));
    }
    Some(D::from(match root {
        "MES" | "M2K" | "YM" => 5,
        "ES" | "RTY" => 50,
        "MNQ" => 2,
        "NQ" => 20,
        "GC" | "MCL" => 100,
        "MGC" => 10,
        "CL" => 1000,
        _ => return None,
    }))
}
pub(super) fn us_day(day: NaiveDate, open: bool) -> i64 {
    let year = day.year();
    let dst = day >= third(year, 3, Weekday::Sun).unwrap() - chrono::Duration::days(7)
        && day < third(year, 11, Weekday::Sun).unwrap() - chrono::Duration::days(14);
    let (h, m) = if open { (14, 30) } else { (21, 0) };
    stamp(day, h - u32::from(dst), m)
}
fn front(t: i64) -> Result<(String, i64)> {
    let y = chrono::DateTime::from_timestamp(t, 0)
        .context(ERROR)?
        .year();
    for year in y..=y + 1 {
        for (month, code) in [(3, 'H'), (6, 'M'), (9, 'U'), (12, 'Z')] {
            let cutoff = us_day(third(year, month, Weekday::Fri).context(ERROR)?, true);
            if cutoff > t {
                return Ok((format!("{code}{:02}", year % 100), cutoff));
            }
        }
    }
    bail!(ERROR)
}
fn yahoo(data: &V, root: &str, symbol: String, expiry: i64) -> Option<Quote> {
    let q = &data["chart"]["result"][0]["meta"];
    if q["symbol"] != symbol
        || q["instrumentType"] != "FUTURE"
        || q["exchangeName"] != "CME"
        || q["currency"] != "USD"
    {
        return None;
    }
    Some(Quote {
        venue: Venue::Cme,
        product: Product::Future,
        root: root.into(),
        symbol,
        expiry,
        face: us_face(root)?,
        strike: D::ZERO,
        fx: D::ONE,
        price: price(&q["regularMarketPrice"]),
        at: q["regularMarketTime"].as_i64()?,
    })
}
fn cme(t: i64) -> Result<Vec<Quote>> {
    let (suffix, expiry) = front(t)?;
    Ok(std::thread::scope(|scope| {
        let handles=["MES","MNQ","ES","NQ","RTY","M2K"].map(|root|{
            let symbol=format!("{root}{suffix}.CME");
            scope.spawn(move||{
                let url=format!("https://query1.finance.yahoo.com/v8/finance/chart/{symbol}?interval=1d&range=5d");
                yahoo(&get(&url,None).ok()?,root,symbol,expiry)
            })
        });
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    }))
}

fn us_options(data: &V, root: &str) -> Result<Vec<Quote>> {
    Ok(rows(&data["results"])?
        .iter()
        .filter_map(|r| {
            let d = &r["details"];
            let product = match d["contract_type"].as_str()? {
                "call" => Product::Call,
                "put" => Product::Put,
                _ => return None,
            };
            let symbol = s(&d["ticker"]);
            let expiry =
                NaiveDate::parse_from_str(d["expiration_date"].as_str()?, "%Y-%m-%d").ok()?;
            let strike = price(&d["strike_price"]);
            if !valid_price(strike)
                || strike.normalize().scale() > 3
                || dec(&d["shares_per_contract"]) != D::from(100)
                || r["underlying_asset"]["ticker"]
                    .as_str()
                    .is_some_and(|v| v != root)
                || d["additional_underlyings"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
            {
                return None;
            }
            let side = if product == Product::Call { 'C' } else { 'P' };
            if symbol
                != format!(
                    "O:{root}{}{side}{:0>8}",
                    expiry.format("%y%m%d"),
                    (strike * D::from(1000)).normalize()
                )
            {
                return None;
            }
            let q = &r["last_quote"];
            let trade = &r["last_trade"];
            let (bid, ask) = (price(&q["bid"]), price(&q["ask"]));
            let qt = ns(&q["last_updated"]);
            let tt = ns(&trade["sip_timestamp"]);
            let (px, at) = if valid_price(bid) && valid_price(ask) && ask >= bid && qt >= tt {
                ((bid + ask) / D::TWO, qt)
            } else {
                (price(&trade["price"]), tt)
            };
            Some(Quote {
                venue: Venue::Massive,
                root: root.to_owned(),
                symbol,
                product,
                strike,
                face: D::from(100),
                expiry: us_day(expiry, false),
                fx: D::ONE,
                price: px,
                at,
            })
        })
        .collect())
}
fn us_futures(specs: &V, quotes: &V, root: &str) -> Result<Vec<Quote>> {
    let prices: HashMap<_, _> = rows(&quotes["results"])?
        .iter()
        .filter(|v| v["product_code"] == root)
        .map(|q| (s(&q["ticker"]), &q["last_trade"]))
        .collect();
    Ok(rows(&specs["results"])?
        .iter()
        .filter_map(|d| {
            let venue = match root {
                "YM" | "MYM" => "XCBT",
                "GC" | "MGC" => "XCEC",
                "CL" | "MCL" => "XNYM",
                _ => "XCME",
            };
            if d["active"] != true
                || d["type"] != "single"
                || d["product_code"] != root
                || d["trading_venue"] != venue
            {
                return None;
            }
            let symbol = s(&d["ticker"]);
            if !symbol.starts_with(root) {
                return None;
            }
            let trade = prices.get(&symbol)?;
            let day = NaiveDate::parse_from_str(d["last_trade_date"].as_str()?, "%Y-%m-%d").ok()?;
            Some(Quote {
                venue: Venue::Massive,
                root: root.to_owned(),
                symbol,
                product: Product::Future,
                strike: D::ZERO,
                face: us_face(root)?,
                expiry: us_day(day, true),
                fx: D::ONE,
                price: price(&trade["price"]),
                at: ns(&trade["last_updated"]),
            })
        })
        .collect())
}
fn massive(input: &str, product: Product, key: &str) -> Result<Vec<Quote>> {
    let text = input.trim().to_ascii_uppercase();
    let mut parts = text.split_whitespace();
    let root = parts.next().unwrap_or_default();
    ensure!(
        (1..=10).contains(&root.len())
            && (root.bytes().all(|c| c.is_ascii_uppercase())
                || (product == Product::Future && root == "M2K")),
        "请输入品种代码"
    );
    if product == Product::Future {
        ensure!(
            us_face(root).is_some() && parts.next().is_none(),
            "仅支持 ES MES NQ MNQ RTY M2K YM MYM GC MGC CL MCL"
        );
        let specs = get(
            &format!("{API}/futures/v1/contracts?product_code={root}&active=true&limit=100"),
            Some(key),
        )?;
        let quotes = get(
            &format!("{API}/futures/v1/snapshot?product_code={root}&limit=100"),
            Some(key),
        )?;
        us_futures(&specs, &quotes, root)
    } else {
        let side = if product == Product::Call {
            "call"
        } else {
            "put"
        };
        let mut url=format!("{API}/v3/snapshot/options/{root}?contract_type={side}&limit=250&sort=expiration_date&order=asc");
        if let Some(exp) = parts.next() {
            let date =
                NaiveDate::parse_from_str(exp, "%Y-%m-%d").context("例如 SPY 2027-03-19 600")?;
            url.push_str(&format!("&expiration_date={date}"));
            if let Some(k) = parts.next() {
                let strike = crate::book::number(k)?;
                ensure!(parts.next().is_none(), "例如 SPY 2027-03-19 600");
                url.push_str(&format!("&strike_price={strike}"));
            }
        }
        us_options(&get(&url, Some(key))?, root)
    }
}

pub(crate) fn fetch(
    venue: Venue,
    product: Product,
    input: &str,
    key: Zeroizing<String>,
) -> Result<Vec<Quote>> {
    let option = product != Product::Future;
    let mut out = match venue {
        Venue::Deribit => {
            let kind = if option { "option" } else { "future" };
            let fetch = |path: &str| {
                get(
                    &format!(
                        "https://www.deribit.com/api/v2/public/{path}?currency=USDC&kind={kind}"
                    ),
                    None,
                )
            };
            deribit(
                &fetch("get_instruments")?,
                &fetch("get_book_summary_by_currency")?,
                option,
            )?
        }
        Venue::Taifex => {
            let report = if option { "Opt" } else { "Fut" };
            taifex(
                &get(
                    &format!("https://openapi.taifex.com.tw/v1/DailyMarketReport{report}"),
                    None,
                )?,
                &get("https://open.er-api.com/v6/latest/USD", None)?,
                now(),
            )?
        }
        Venue::Cme => {
            ensure!(!option, "请选择支持期权的市场");
            cme(now())?
        }
        Venue::Massive => massive(input, product, &key)?,
        Venue::China => bail!("请按交易所查询境内合约"),
    };
    let t = now();
    out.retain(|q| q.product == product && q.snapshot(t).is_ok());
    out.sort_by_key(|q| {
        (
            q.expiry,
            match q.root.as_str() {
                "BTC" | "MES" | "TX" => 0,
                "ETH" | "MNQ" | "MTX" => 1,
                _ => 2,
            },
            q.root.clone(),
            q.strike,
            std::cmp::Reverse(q.at),
        )
    });
    let mut seen = HashSet::new();
    out.retain(|q| seen.insert(q.symbol.clone()));
    ensure!(!out.is_empty(), NO_QUOTES);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn massive_contracts_and_wrong_exchanges() {
        let mut rows = json!({"results":[{"ticker":"ESZ6","active":true,"type":"single","product_code":"ES","trading_venue":"XCME","last_trade_date":"2026-12-18"}]});
        let quotes = json!({"results":[{"ticker":"ESZ6","product_code":"ES","last_trade":{"price":6200.5,"last_updated":1790000000000000000_i64}}]});
        let q = us_futures(&rows, &quotes, "ES").unwrap().pop().unwrap();
        assert_eq!(q.face, D::from(50));
        q.current(1790000000).unwrap();
        rows["results"][0]["trading_venue"] = json!("XCEC");
        assert!(us_futures(&rows, &quotes, "ES").unwrap().is_empty());
        let chain = json!({"results":[{"details":{"ticker":"O:SPY270319P00600000","contract_type":"put","strike_price":600,"shares_per_contract":100,"expiration_date":"2027-03-19"},"last_quote":{"bid":2.5,"ask":2.7,"last_updated":1790000000000000000_i64}}]});
        let q = us_options(&chain, "SPY").unwrap().pop().unwrap();
        assert_eq!((q.product, q.price), (Product::Put, D::new(26, 1)));
        assert!(us_options(&chain, "QQQ").unwrap().is_empty());
        assert!(massive("ES?url=x", Product::Future, "").is_err());
        assert!(massive("SPY", Product::Call, "").is_err());
    }
    #[test]
    fn roll_and_monthly_only() {
        let t = stamp(NaiveDate::from_ymd_opt(2026, 12, 29).unwrap(), 0, 0);
        let (code, end) = front(t).unwrap();
        assert_eq!(code, "H27");
        assert_eq!(front(end).unwrap().0, "M27");
        let fx = json!({"result":"success","base_code":"USD","rates":{"TWD":32},"time_last_update_unix":t});
        let data = json!([{"Date":"20261228","Contract":"TXO","TradingSession":"一般","ContractMonth(Week)":"202701","CallPut":"買權","StrikePrice":"30000","SettlementPrice":"150"}]);
        let q = taifex(&data, &fx, t).unwrap().pop().unwrap();
        q.snapshot(t).unwrap();
        assert!(q.current(t).is_err());
        assert_eq!(q.symbol, "TXO-202701-30000-C");
        assert_eq!(q.face, D::from(50));
        let mut weekly = data;
        weekly[0]["ContractMonth(Week)"] = json!("202701W1");
        assert!(taifex(&weekly, &fx, t).unwrap().is_empty());
        assert!(taifex(&weekly, &fx, t + 700000).is_err());
    }
}
