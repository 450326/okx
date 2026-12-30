//! Settlement uses the exact expiration session. Last trade and mark are never substitutes.
use super::{
    feeds::{get, price},
    valid_price, Product, Quote, Venue, D,
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, NaiveDate};
use serde_json::Value;

const PENDING: &str = "结算数据尚未公布";

pub(super) fn us_ticker(q: &Quote) -> Option<String> {
    if q.venue != Venue::Cme {
        return Some(q.symbol.clone());
    }
    let suffix = q.symbol.strip_suffix(".CME")?.strip_prefix(&q.root)?;
    let day = DateTime::from_timestamp(q.expiry, 0)?;
    let code = match day.format("%m").to_string().as_str() {
        "03" => "H",
        "06" => "M",
        "09" => "U",
        "12" => "Z",
        _ => return None,
    };
    (suffix == format!("{code}{}", day.format("%y")))
        .then(|| format!("{}{code}{}", q.root, &suffix[2..]))
}
fn parse(q: &Quote, day: NaiveDate, data: &Value) -> Option<D> {
    let amount = match q.venue {
        Venue::Deribit => {
            let r = data["result"]["data"]
                .as_array()?
                .iter()
                .find(|v| v["date"] == day.to_string())?;
            price(&r["delivery_price"])
        }
        Venue::Taifex => {
            let month = day.format("%Y%m").to_string();
            let date = day.format("%Y%m%d").to_string();
            let r = data.as_array()?.iter().find(|v| {
                v["TheFinalSettlementDay"] == date
                    && v["DeliveryMonth"] == month
                    && v["Contract"]
                        .as_str()
                        .is_some_and(|c| c.split('/').any(|s| s.trim() == q.root))
            })?;
            price(&r["TheFinalSettlementPrice"])
        }
        Venue::Cme | Venue::Massive if q.product == Product::Future => {
            let sym = us_ticker(q)?;
            let r = data["results"]
                .as_array()?
                .iter()
                .find(|r| r["ticker"] == sym && r["session_end_date"] == day.to_string())?;
            price(&r["settlement_price"])
        }
        _ => {
            if data["status"] != "OK" || data["symbol"] != q.root || data["from"] != day.to_string()
            {
                return None;
            }
            price(&data["close"])
        }
    };
    valid_price(amount).then_some(amount)
}
// The public JSON archive can lag the exchange's monthly tables.
// Check the header, session day and delivery month. Never accept a nearby weekly series.
fn tw_table(html: &str, day: NaiveDate, option: bool) -> Option<D> {
    let label = if option { "TXO" } else { "TX/MTX/TMF" };
    let date = day.format("%Y/%m/%d").to_string();
    let month = day.format("%Y%m").to_string();
    let html = html.to_ascii_lowercase();
    for table in html.split("<table").skip(1) {
        let Some((headers, body)) = table.split_once("</thead>") else {
            continue;
        };
        let mut cols = headers.split("</th>");
        if !cols.next().is_some_and(|v| v.contains("結算日"))
            || !cols.next().is_some_and(|v| v.contains("契約"))
            || !cols
                .next()
                .is_some_and(|v| v.contains(&label.to_ascii_lowercase()))
        {
            continue;
        }
        for tr in body.split("</table>").next()?.split("</tr>") {
            let mut cells = tr.split("<td").skip(1).map(|s| {
                s.split_once('>')?
                    .1
                    .split_once("</td>")
                    .map(|(v, _)| v.trim())
            });
            if cells.next().flatten() != Some(date.as_str())
                || cells.next().flatten() != Some(month.as_str())
            {
                continue;
            }
            let px = D::from_str_exact(cells.next()??).ok()?;
            return valid_price(px).then_some(px);
        }
    }
    None
}
fn tw_public(day: NaiveDate, option: bool) -> Result<D> {
    use std::io::Read;
    let report = if option { "optIndxFSP" } else { "futIndxFSP" };
    let mut s = String::new();
    crate::market::client()
        .get(&format!("https://www.taifex.com.tw/cht/5/{report}"))
        .set("User-Agent", "Mozilla/5.0 OKX-AI-Agent")
        .call()
        .ok()
        .context(PENDING)?
        .into_reader()
        .take(2_097_152)
        .read_to_string(&mut s)
        .ok()
        .context(PENDING)?;
    tw_table(&s, day, option).context(PENDING)
}
pub(crate) fn settlement(q: &Quote, key: Option<&str>) -> Result<D> {
    q.validate()?;
    ensure!(q.expiry <= crate::book::now(), "尚未到期");
    let day = DateTime::from_timestamp(q.expiry, 0)
        .context(PENDING)?
        .date_naive();
    let data = match q.venue {
        Venue::China => return super::china::settlement(q, day),
        Venue::Deribit => {
            let t = q.expiry * 1000;
            let index = q.root.to_ascii_lowercase();
            get(&format!("https://www.deribit.com/api/v2/public/get_delivery_prices?index_name={index}_usdc&start_timestamp={t}&end_timestamp={t}"),None)?
        }
        Venue::Taifex => {
            if let Ok(px) = tw_public(day, q.product != Product::Future) {
                return Ok(px);
            }
            get(
                "https://openapi.taifex.com.tw/v1/FinalSettlementPrice",
                None,
            )?
        }
        _ => {
            let key = key.context("请连接 Massive 查询到期结算")?;
            let url = if q.product == Product::Future {
                let sym = us_ticker(q).context(PENDING)?;
                let start = day - chrono::Duration::days(5);
                format!("https://api.massive.com/futures/v1/aggs/{sym}?resolution=1session&window_start.gte={start}&window_start.lte={day}&limit=10")
            } else {
                format!(
                    "https://api.massive.com/v1/open-close/{}/{day}?adjusted=false",
                    q.root
                )
            };
            get(&url, Some(key))?
        }
    };
    parse(q, day, &data).context(PENDING)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn sample() -> Quote {
        Quote {
            venue: Venue::Deribit,
            symbol: "BTC_USDC-25DEC26".into(),
            root: "BTC".into(),
            product: Product::Future,
            face: D::ONE,
            expiry: 1798185600,
            at: 1798185500,
            price: 50000.into(),
            strike: D::ZERO,
            fx: D::ONE,
        }
    }
    #[test]
    fn taiwan_monthly_table_rejects_weeklies_and_shifted_columns() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let html="<table><thead><th>結算日</th><th>契約</th><th>TX/MTX/TMF</th></thead><TR><TD>2026/12/16</TD><TD>202612W3</TD><TD>456</TD></TR><TR><TD>2026/12/16</TD><TD>202612</TD><TD align=right>36834</TD></TR></table>";
        assert_eq!(tw_table(html, day, false), Some(36834.into()));
        assert!(tw_table(html, day, true).is_none());
        assert!(tw_table(html, day.succ_opt().unwrap(), false).is_none());
        assert!(tw_table(&html.replace("36834", "-"), day, false).is_none());
    }
    #[test]
    #[ignore = "TAIFEX public monthly settlement tables"]
    fn public_tw_monthly() {
        use chrono::{Datelike, Duration, Utc};
        let mut day = Utc::now().date_naive() - Duration::days(3);
        while !(day.weekday() == chrono::Weekday::Wed && (15..=21).contains(&day.day())) {
            day -= Duration::days(1);
        }
        let future = tw_public(day, false).unwrap();
        assert_eq!(future, tw_public(day, true).unwrap());
    }
    #[test]
    fn session_and_contract_must_match() {
        let mut q = sample();
        let day = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let data = json!({"result":{"data":[{"date":"2026-12-24","delivery_price":90},{"date":"2026-12-25","delivery_price":99}]}});
        assert_eq!(parse(&q, day, &data), Some(99.into()));
        assert_eq!(parse(&q, day.succ_opt().unwrap(), &data), None);
        q.venue = Venue::Taifex;
        q.root = "MTX".into();
        let data = json!([{"Contract":"TX/MTX/TMF","TheFinalSettlementDay":"20261225","DeliveryMonth":"202612","TheFinalSettlementPrice":"30010"}]);
        assert_eq!(parse(&q, day, &data), Some(30010.into()));
        q.root = "TXO".into();
        assert!(parse(&q, day, &data).is_none());
        q.venue = Venue::Cme;
        q.root = "MES".into();
        q.symbol = "MESZ26.CME".into();
        let mut d =
            json!({"results":[{"ticker":"MESZ6","session_end_date":"2026-12-25","close":6200}]});
        assert!(parse(&q, day, &d).is_none());
        d["results"][0]["settlement_price"] = json!(6202);
        assert_eq!(parse(&q, day, &d), Some(6202.into()));
        q.symbol = "MESZ27.CME".into();
        assert!(parse(&q, day, &d).is_none());
        q.venue = Venue::Massive;
        q.product = Product::Put;
        q.root = "SPY".into();
        let mut d = json!({"status":"OK","from":"2026-12-25","symbol":"SPY","close":600});
        assert_eq!(parse(&q, day, &d), Some(600.into()));
        d["close"] = json!(0);
        assert!(parse(&q, day, &d).is_none());
    }
    #[test]
    #[ignore = "Public historical delivery data"]
    fn published_delivery() {
        assert!(settlement(&sample(), None).unwrap() > D::ZERO);
    }
}
