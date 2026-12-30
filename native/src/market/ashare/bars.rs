use super::{eastmoney_get, list, s, secid, tencent_get, V};
use crate::market::Bar;
use anyhow::{ensure, Context, Result};
use chrono::{NaiveDate, NaiveDateTime};

const PERIODS: [u16; 7] = [1, 5, 15, 30, 60, 60, 101];
const CST: i64 = 8 * 3600;

fn parse_time(val: &str) -> Option<i64> {
    let local = match val.len() {
        10 => NaiveDate::parse_from_str(val, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)?,
        12 => NaiveDateTime::parse_from_str(val, "%Y%m%d%H%M").ok()?,
        16 => NaiveDateTime::parse_from_str(val, "%Y-%m-%d %H:%M").ok()?,
        _ => return None,
    };
    Some(local.and_utc().timestamp() - CST)
}
fn parse_bar(fields: &[&str]) -> Option<Bar> {
    let [time, open, close, high, low, volume, ..] = fields else {
        return None;
    };
    let b = Bar {
        ts: parse_time(time)?,
        open: open.parse().ok()?,
        close: close.parse().ok()?,
        high: high.parse().ok()?,
        low: low.parse().ok()?,
        volume: volume.parse().ok()?,
    };
    (b.ts > 0
        && b.volume.is_finite()
        && b.volume >= 0.
        && b.high.is_finite()
        && b.low > 0.
        && (b.low..=b.high).contains(&b.open)
        && (b.low..=b.high).contains(&b.close))
    .then_some(b)
}
fn finish(mut bars: Vec<Bar>, period: usize) -> Result<Vec<Bar>> {
    ensure!(!bars.is_empty(), "A 股暂无 K 线");
    bars.sort_by_key(|b| b.ts);
    bars.dedup_by_key(|b| b.ts);
    if period != 5 {
        return Ok(bars);
    }
    // A four-hour session spans lunch. UTC buckets would split a single trading date.
    let mut out: Vec<Bar> = Vec::new();
    let day = |ts: i64| (ts + CST) / 86400;
    for b in bars {
        if let Some(last) = out.last_mut().filter(|p| day(p.ts) == day(b.ts)) {
            last.high = last.high.max(b.high);
            last.low = last.low.min(b.low);
            last.close = b.close;
            last.volume += b.volume;
        } else {
            out.push(b)
        }
    }
    Ok(out)
}
fn east(v: &V, symbol: &str, period: usize) -> Result<Vec<Bar>> {
    let data = &v["data"];
    ensure!(
        data["code"] == symbol[2..] && data["market"] == u8::from(symbol.starts_with("sh")),
        "K 线标的不匹配"
    );
    let bars = list(&data["klines"])?
        .iter()
        .filter_map(|r| parse_bar(&r.as_str()?.split(',').collect::<Vec<_>>()))
        .collect();
    finish(bars, period)
}
fn qq(v: &V, symbol: &str, key: &str, period: usize) -> Result<Vec<Bar>> {
    let bars = list(&v["data"][symbol][key])?
        .iter()
        .filter_map(|r| {
            let columns = r.as_array()?.iter().take(6).map(s).collect::<Vec<_>>();
            parse_bar(&columns.iter().map(String::as_str).collect::<Vec<_>>())
        })
        .collect();
    finish(bars, period)
}
pub fn candles(symbol: &str, period: usize) -> Result<Vec<Bar>> {
    let klt = *PERIODS.get(period).context("无效的 K 线周期")?;
    let id = secid(symbol)?;
    let limit = if period == 5 { 640 } else { 200 };
    let url = format!(
        "https://push2his.eastmoney.com/api/qt/stock/kline/get?secid={id}\
         &fields1=f1,f2,f3,f4,f5,f6&fields2=f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61\
         &klt={klt}&fqt=0&end=20500101&lmt={limit}"
    );
    if let Ok(bars) = eastmoney_get(&url).and_then(|v| east(&v, symbol, period)) {
        return Ok(bars);
    }
    // Both vendors use unadjusted prices. Do not join adjusted and raw time series.
    let (key, url) = if klt == 101 {
        let api = "https://web.ifzq.gtimg.cn/appstock/app/fqkline/get";
        (
            "day".to_owned(),
            format!("{api}?param={symbol},day,,,{limit},"),
        )
    } else {
        let api = "https://ifzq.gtimg.cn/appstock/app/kline/mkline";
        (
            format!("m{klt}"),
            format!("{api}?param={symbol},m{klt},,{limit}"),
        )
    };
    let raw = tencent_get(&url)?;
    let v: V = serde_json::from_str(&String::from_utf8_lossy(&raw)).context("A 股 K 线格式错误")?;
    qq(&v, symbol, &key, period)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn periods_dates_and_midday_break() {
        assert_eq!(PERIODS, [1, 5, 15, 30, 60, 60, 101]);
        let data = json!({"data":{"code":"600519","market":1,"klines":[
            "2026-12-28 10:30,10,11,13,9,100","2026-12-28 11:30,11,12,12,8,200",
            "2026-12-28 14:00,12,15,16,10,300","2026-12-28 15:00,15,14,15,13,40",
            "2026-12-29 10:30,15,17,18,15,80","2026-12-29 11:30,0,2,1,1,10"]}});
        let v = east(&data, "sh600519", 5).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(
            (v[0].open, v[0].close, v[0].high, v[0].low, v[0].volume),
            (10., 14., 16., 8., 640.)
        );
        assert!(east(&data, "sz000001", 0).is_err());
        let v = json!({"data":{"sz000001":{"day":[["2026-12-28","10","12","13","9","300"]],"m1":[["202612281501","10","12","13","9","300"]]}}});
        assert_eq!(
            qq(&v, "sz000001", "m1", 0).unwrap()[0].ts
                - qq(&v, "sz000001", "day", 6).unwrap()[0].ts,
            15 * 3600 + 60
        );
        assert_eq!(parse_time("1970-01-01 08:01"), Some(60));
    }
}
