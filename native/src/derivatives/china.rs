//! Exact-contract Chinese paper instruments. The catalogue alone never enables a fill.
use super::{
    catalog::lookup,
    feeds::{get, price, third},
    valid_price, Product, Quote, Venue, D,
};
use crate::{book::now, market::s};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Timelike, Weekday};
use serde_json::Value as V;
use std::sync::Mutex;

const PENDING: &str = "结算数据尚未公布";
const ETF: &[&str] = &[
    "510050", "510300", "510500", "588000", "588080", "159901", "159915", "159919", "159922",
];

fn index(root: &str) -> Option<(&'static str, &'static str, i32)> {
    Some(match root {
        "IF" => ("沪深300", "000300", 300),
        "IH" => ("上证50", "000016", 300),
        "IC" => ("中证500", "000905", 200),
        "IM" => ("中证1000", "000852", 200),
        "IO" => ("沪深300", "000300", 100),
        "HO" => ("上证50", "000016", 100),
        "MO" => ("中证1000", "000852", 100),
        _ => return None,
    })
}
fn expiry(day: NaiveDate) -> i64 {
    day.and_hms_opt(7, 0, 0).unwrap().and_utc().timestamp()
}
fn month_expiry(month: &str) -> Option<i64> {
    if month.len() != 4 || !month.bytes().all(|v| v.is_ascii_digit()) {
        return None;
    }
    Some(expiry(third(
        2000 + month[..2].parse::<i32>().ok()?,
        month[2..].parse().ok()?,
        Weekday::Fri,
    )?))
}
pub(super) fn description(q: &Quote) -> String {
    if q.product == Product::Future {
        return format!("{} {}", index(&q.root).map_or("", |s| s.0), q.symbol);
    }
    let name = index(&q.root).map_or(q.root.as_str(), |s| s.0);
    format!("{name} {} {}", q.product.title(), q.strike.normalize())
}
pub(super) fn valid_spec(q: &Quote) -> bool {
    if ETF.contains(&q.root.as_str()) {
        return q.product != Product::Future
            && q.face == D::from(10000)
            && q.symbol.len() == 8
            && q.symbol
                .starts_with(if q.root.starts_with('5') { "10" } else { "90" })
            && q.symbol.bytes().all(|c| c.is_ascii_digit())
            && q.expiry.rem_euclid(86400) == 7 * 3600;
    }
    let Some((_, _, face)) = index(&q.root) else {
        return false;
    };
    let Some(rest) = q.symbol.strip_prefix(&q.root) else {
        return false;
    };
    let Some(month) = rest.get(..4) else {
        return false;
    };
    if q.face != D::from(face) || month_expiry(month) != Some(q.expiry) {
        return false;
    }
    if q.product == Product::Future {
        face != 100 && rest.len() == 4
    } else {
        face == 100
            && rest[4..]
                == format!(
                    "-{}-{}",
                    if q.product == Product::Call { "C" } else { "P" },
                    q.strike.normalize()
                )
    }
}
pub(super) fn secid(q: &Quote) -> Option<String> {
    if !valid_spec(q) {
        return None;
    }
    Some(if q.product == Product::Future {
        format!("220.{}", q.symbol)
    } else if q.root.len() == 6 {
        format!(
            "{}.{}",
            if q.root.starts_with('5') { 10 } else { 12 },
            q.symbol
        )
    } else {
        format!("221.{}", q.symbol)
    })
}

pub(super) fn rate() -> Option<D> {
    static CACHE: Mutex<Option<(i64, D)>> = Mutex::new(None);
    let mut cached = CACHE.lock().ok()?;
    let t = now();
    if let Some((until, rate)) = *cached {
        if t < until {
            return Some(rate);
        }
    }
    let v = get("https://open.er-api.com/v6/latest/USD", None).ok()?;
    let rate = price(&v["rates"]["CNY"]);
    let at = v["time_last_update_unix"].as_i64()?;
    if v["result"] != "success"
        || v["base_code"] != "USD"
        || !(t - 604800..=t + 60).contains(&at)
        || !(D::from(3)..=D::from(15)).contains(&rate)
    {
        return None;
    }
    *cached = Some(((t + 3600).min(at + 604800), rate));
    Some(rate)
}

pub(super) fn parse(row: &V, fx: D) -> Option<Quote> {
    let market = row["f13"].as_i64()?;
    let id = row["f12"].as_str()?;
    let name = row["f14"].as_str()?;
    let (symbol, root, product, strike, cutoff, face) = match market {
        220 => {
            let root = id.get(..2)?;
            (
                id.to_owned(),
                root,
                Product::Future,
                D::ZERO,
                month_expiry(id.get(2..)?)?,
                index(root)?.2,
            )
        }
        221 => {
            let mut parts = id.split('-');
            let contract = parts.next()?;
            let root = contract.get(..2)?;
            let product = match parts.next()? {
                "C" => Product::Call,
                "P" => Product::Put,
                _ => return None,
            };
            (
                id.to_owned(),
                root,
                product,
                parts.next()?.parse().ok()?,
                month_expiry(contract.get(2..)?)?,
                100,
            )
        }
        10 | 12 => {
            let root = row["f331"].as_str()?;
            if !ETF.contains(&root)
                || (market == 10) != root.starts_with('5')
                || row["f332"] != i32::from(market == 10)
                || !name.ends_with(|c: char| c.is_ascii_digit())
            {
                return None;
            }
            let product = if name.contains('购') {
                Product::Call
            } else if name.contains('沽') {
                Product::Put
            } else {
                return None;
            };
            let day = NaiveDate::parse_from_str(&s(&row["f301"]), "%Y%m%d").ok()?;
            (
                id.to_owned(),
                root,
                product,
                price(&row["f161"]),
                expiry(day),
                10000,
            )
        }
        _ => return None,
    };
    let q = Quote {
        venue: Venue::China,
        root: root.into(),
        symbol,
        product,
        strike,
        expiry: cutoff,
        face: D::from(face),
        fx,
        price: price(&row["f2"]),
        at: row["f124"].as_i64()?,
    };
    q.validate().ok()?;
    Some(q)
}

// The directory timestamp can advance with a book change. Also require a dated,
// same-price last trade for the exact contract during the daytime session.
fn last_trade(q: &Quote, details: &V) -> Option<i64> {
    let data = &details["data"];
    let id = secid(q)?;
    let (market, code) = id.split_once('.')?;
    if s(&data["market"]) != market || data["code"] != code {
        return None;
    }
    let mut fields = data["details"].as_array()?.last()?.as_str()?.split(',');
    let time = NaiveTime::parse_from_str(fields.next()?, "%H:%M:%S").ok()?;
    if fields.next()?.parse::<D>().ok()? != q.price || fields.next()?.parse::<u64>().ok()? == 0 {
        return None;
    }
    let sec = time.num_seconds_from_midnight();
    if !(34200..=41400).contains(&sec) && !(46800..=54000).contains(&sec) {
        return None;
    }
    let day = DateTime::from_timestamp(q.at + 28800, 0)?.date_naive();
    if day.weekday().number_from_monday() > 5 {
        return None;
    }
    let stamp = day.and_time(time).and_utc().timestamp() - 28800;
    (stamp.abs_diff(q.at) <= 3).then_some(stamp * 1000)
}
pub(super) fn poll(
    group: &[(String, Quote)],
    mut send: impl FnMut(&Quote, i64, D),
    active: impl Fn() -> bool,
) -> Result<()> {
    for chunk in group.chunks(40) {
        if !active() {
            break;
        }
        let ids: Vec<_> = chunk.iter().map(|(id, _)| id.clone()).collect();
        for r in lookup(&ids)? {
            let Some((id, watched)) = chunk
                .iter()
                .find(|(id, _)| *id == format!("{}.{}", r["f13"], s(&r["f12"])))
            else {
                continue;
            };
            let Some(q) = parse(&r, watched.fx) else {
                continue;
            };
            if !active() {
                return Ok(());
            }
            if !watched.same_spec(&q) || q.current(now()).is_err() {
                continue;
            }
            let data=get(&format!("https://push2.eastmoney.com/api/qt/stock/details/get?secid={id}&fields1=f1,f2,f3,f4,f5&fields2=f51,f52,f53,f54,f55&pos=-3"),None)?;
            if let Some(ms) = last_trade(&q, &data) {
                send(watched, ms, q.price)
            }
        }
    }
    Ok(())
}

fn closing_price(v: &V, market: i32, code: &str, day: NaiveDate) -> Option<D> {
    let d = &v["data"];
    if d["market"] != market || d["code"] != code {
        return None;
    }
    let mut parts = d["klines"].as_array()?.first()?.as_str()?.split(',');
    if parts.next()? != day.to_string() {
        return None;
    }
    let close = parts.nth(1)?.parse().ok()?;
    valid_price(close).then_some(close)
}
pub(super) fn settlement(q: &Quote, day: NaiveDate) -> Result<D> {
    // Local cash simulation uses the exact day's unadjusted underlying close.
    ensure!(now() >= q.expiry + 15 * 60, PENDING);
    let code = index(&q.root).map_or(q.root.as_str(), |s| s.1);
    let market = i32::from(!code.starts_with("159"));
    let date = day.format("%Y%m%d");
    let v=get(&format!("https://push2his.eastmoney.com/api/qt/stock/kline/get?secid={market}.{code}&klt=101&fqt=0&beg={date}&end={date}&fields1=f1,f2,f3,f4,f5,f6&fields2=f51,f52,f53,f54,f55,f56"),None)?;
    closing_price(&v, market, code, day).context(PENDING)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::{
        listed::{Action, Trade},
        Book,
    };
    use serde_json::json;
    #[test]
    fn verify_tick_source_time_identity_and_cash_expiry() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let t = expiry(day) - 30;
        let mut r = json!({"f13":10,"f12":"10012909","f14":"500ETF沽1月6250","f2":0.147,"f124":t,"f331":"510500","f332":1,"f161":6.25,"f301":20270127});
        let q = parse(&r, D::from(7)).unwrap();
        let mut d =
            json!({"data":{"market":10,"code":"10012909","details":["14:59:29,0.147,4,0,1"]}});
        assert_eq!(last_trade(&q, &d), Some((t - 1) * 1000));
        for bad in [
            "14:58:00,0.147,1,0,1",
            "14:59:29,0.151,3,0,1",
            "14:59:29,0.147,0,0,1",
            "15:10:03,0.147,1,0,1",
        ] {
            d["data"]["details"][0] = json!(bad);
            assert_eq!(last_trade(&q, &d), None)
        }
        r["f332"] = json!(0);
        assert!(parse(&r, D::from(7)).is_none());
        let mut b = Book::default();
        let buy = Trade {
            quote: q.clone(),
            qty: 1,
            action: Action::Open {
                long: true,
                leverage: 1,
            },
        };
        assert!(b.execute_listed(&buy, t + 4).is_err());
        b.execute_listed(&buy, t).unwrap();
        assert_eq!(b.listed[0].reserve(), D::from(210));
        b.check_listed().unwrap();
        let close = json!({"data":{"market":1,"code":"510500","klines":["2027-01-27,6.14,6.11,6.15,6.05,10"]}});
        let expiry = DateTime::from_timestamp(q.expiry, 0).unwrap().date_naive();
        assert!(closing_price(&close, 1, "510500", day).is_none());
        assert!(closing_price(&close, 1, "510050", expiry).is_none());
        let px = closing_price(&close, 1, "510500", expiry).unwrap();
        assert_eq!(px, D::new(611, 2));
        let settle = Trade {
            quote: q.clone(),
            qty: 1,
            action: Action::Settle(b.listed[0].id, px),
        };
        assert_eq!(
            b.listed_cost(&settle, q.expiry).unwrap().price,
            D::new(14, 2)
        );
        b.execute_listed(&settle, q.expiry).unwrap();
        assert!(b.listed.is_empty());
    }
}
