//! A fresh, exact-contract feed is required in addition to directory snapshots.
//! One connection per product group. The UI drains a bounded latest-value cache.
use super::{
    feeds::{get, price},
    settle::us_ticker,
    valid_price, Product, Quote, Venue, D,
};
use crate::{book::now, market::client};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Datelike, NaiveDateTime, Timelike};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Read,
    sync::{Arc, Mutex, Weak},
    thread,
    time::{Duration, Instant},
};
use tungstenite::{client::connect_with_config, stream::MaybeTlsStream, Message};
use zeroize::Zeroizing;

type Watch = Vec<(String, Quote)>;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Feed {
    Deribit,
    Taiwan,
    China,
    Futures,
    Options,
}
impl Feed {
    fn for_quote(q: &Quote) -> Self {
        match q.venue {
            Venue::Taifex => Self::Taiwan,
            Venue::China => Self::China,
            Venue::Deribit => Self::Deribit,
            _ if q.product == Product::Future => Self::Futures,
            _ => Self::Options,
        }
    }
    fn public(self) -> bool {
        matches!(self, Self::Deribit | Self::Taiwan | Self::China)
    }
}
#[derive(Default)]
struct Cache {
    ticks: HashMap<String, (Quote, i64, Instant)>,
    errors: HashMap<String, &'static str>,
}
#[derive(Default)]
pub(crate) struct Stream {
    watch: Vec<Quote>,
    cache: Arc<Mutex<Cache>>,
}
fn recent(ms: i64, received: Instant) -> bool {
    let wall = chrono::Utc::now().timestamp_millis();
    (wall - 3000..=wall + 1000).contains(&ms) && received.elapsed() < Duration::from_secs(3)
}
impl Stream {
    pub fn configure(&mut self, mut watch: Vec<Quote>, key: Option<&Zeroizing<String>>) {
        watch.retain(|q| {
            q.expiry > now()
                && q.validate().is_ok()
                && (key.is_some() || Feed::for_quote(q).public())
        });
        watch.sort_by_key(Quote::key);
        watch.dedup_by(|a, b| a.same_spec(b));
        if self.watch.len() == watch.len()
            && self
                .watch
                .iter()
                .zip(&watch)
                .all(|(a, b)| a.same_spec(b) && a.fx == b.fx)
        {
            return;
        }
        self.cache = Default::default();
        self.watch = watch;
        for feed in [
            Feed::Deribit,
            Feed::Taiwan,
            Feed::China,
            Feed::Futures,
            Feed::Options,
        ] {
            let group: Watch = self
                .watch
                .iter()
                .filter(|q| Feed::for_quote(q) == feed)
                .filter_map(|q| Some((wire_symbol(q)?, q.clone())))
                .collect();
            if group.is_empty() {
                continue;
            }
            let weak = Arc::downgrade(&self.cache);
            let credential = if feed.public() { None } else { key.cloned() };
            thread::spawn(move || run(feed, group, weak, credential));
        }
    }
    pub fn fresh(&self, q: &Quote) -> bool {
        self.cache.lock().ok().is_some_and(|c| {
            c.ticks.get(&q.key()).is_some_and(|(v, ms, at)| {
                v.same_spec(q)
                    && v.at >= q.at
                    && v.price == q.price
                    && v.fx == q.fx
                    && recent(*ms, *at)
                    && q.current(now()).is_ok()
            })
        })
    }
    pub fn message(&self, q: &Quote) -> Option<&'static str> {
        self.cache.lock().ok()?.errors.get(&q.key()).copied()
    }
    pub fn prices(&self) -> Vec<Quote> {
        let t = now();
        self.cache
            .lock()
            .map(|c| {
                c.ticks
                    .values()
                    .filter(|(v, ms, at)| recent(*ms, *at) && v.current(t).is_ok())
                    .map(|(v, _, _)| v.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
    #[cfg(test)]
    pub fn inject(&mut self, q: &Quote, fresh: bool) {
        let at = if fresh {
            Instant::now()
        } else {
            Instant::now() - Duration::from_secs(5)
        };
        self.cache
            .lock()
            .unwrap()
            .ticks
            .insert(q.key(), (q.clone(), q.at * 1000, at));
    }
}
fn wire_symbol(q: &Quote) -> Option<String> {
    if q.venue == Venue::China {
        return super::china::secid(q);
    }
    if q.venue != Venue::Taifex {
        return us_ticker(q);
    }
    let day = DateTime::from_timestamp(q.expiry, 0)?;
    let series =
        (b'A' + day.month0() as u8 + if q.product == Product::Put { 12 } else { 0 }) as char;
    let year = day.year() % 10;
    let id = match q.root.as_str() {
        "TX" => "TXF".to_owned(),
        "MTX" => "MXF".to_owned(),
        "TMF" => "TMF".to_owned(),
        "TXO" => format!("TXO{}", q.strike.normalize()),
        _ => return None,
    };
    let suffix = if q.root == "TXO" { "N" } else { "M" };
    Some(format!("{id}{series}{year}-{suffix}"))
}
fn update(weak: &Weak<Mutex<Cache>>, q: &Quote, ms: i64, px: D) {
    let mut v = q.clone();
    v.price = px;
    v.at = ms / 1000;
    if !recent(ms, Instant::now()) || v.current(now()).is_err() {
        return;
    }
    if let Some(shared) = weak.upgrade() {
        if let Ok(mut c) = shared.lock() {
            let key = v.key();
            if c.ticks.get(&key).is_some_and(|(_, prev, _)| *prev > ms) {
                return;
            }
            c.errors.remove(&key);
            c.ticks.insert(key, (v, ms, Instant::now()));
        }
    }
}
fn tw_time(v: &Value) -> Option<i64> {
    let wall = NaiveDateTime::parse_from_str(
        &format!("{}{}", v["CDate"].as_str()?, v["CTime"].as_str()?),
        "%Y%m%d%H%M%S",
    )
    .ok()?;
    // The after-hours session retains its opening date after midnight.
    Some(wall.and_utc().timestamp() - 8 * 3600 + if wall.hour() <= 5 { 86400 } else { 0 })
}
fn taiwan(group: &Watch, weak: &Weak<Mutex<Cache>>) -> Result<()> {
    for chunk in group.chunks(32) {
        if weak.strong_count() == 0 {
            break;
        }
        let ids: Vec<_> = chunk.iter().map(|(id, _)| id).collect();
        let response = client()
            .post("https://mis.taifex.com.tw/futures/api/getQuoteDetail")
            .timeout(Duration::from_secs(4))
            .set("Content-Type", "application/json")
            .set("User-Agent", "Mozilla/5.0 OKX-AI-Agent")
            .send_string(&json!({"SymbolID":ids}).to_string())?;
        let data: Value = serde_json::from_reader(response.into_reader().take(1_048_576))?;
        ensure!(data["RtCode"] == "0", "行情异常");
        for r in data["RtData"]["QuoteList"].as_array().context("行情异常")? {
            if let (Some((_, q)), Some(t)) = (
                chunk.iter().find(|(id, _)| r["SymbolID"] == **id),
                tw_time(r),
            ) {
                update(weak, q, t * 1000, price(&r["CLastPrice"]));
            }
        }
    }
    Ok(())
}
fn midpoint(r: &Value) -> Option<D> {
    let (bid, ask) = (price(&r["bp"]), price(&r["ap"]));
    if !valid_price(bid) || !valid_price(ask) || ask < bid {
        return None;
    }
    Some(((bid + ask) / D::TWO).round_dp(12))
}
fn deribit(r: &Value, group: &Watch, weak: &Weak<Mutex<Cache>>) {
    if r["state"] == "open" {
        if let Some((_, q)) = group
            .iter()
            .find(|(name, _)| r["instrument_name"] == **name)
        {
            update(
                weak,
                q,
                r["timestamp"].as_i64().unwrap_or_default(),
                price(&r["mark_price"]),
            );
        }
    }
}
fn socket(feed: Feed, group: &Watch, weak: &Weak<Mutex<Cache>>, key: Option<&str>) -> Result<()> {
    let url = match feed {
        Feed::Deribit => "wss://www.deribit.com/ws/api/v2",
        Feed::Options => "wss://socket.massive.com/options",
        Feed::Futures => "wss://socket.massive.com/futures",
        Feed::Taiwan | Feed::China => unreachable!(),
    };
    let (mut ws, _) = connect_with_config(url, None, 0)?;
    if let MaybeTlsStream::Rustls(s) = ws.get_ref() {
        s.get_ref().set_read_timeout(Some(Duration::from_secs(6)))?;
        s.get_ref()
            .set_write_timeout(Some(Duration::from_secs(4)))?;
    }
    if weak.strong_count() == 0 {
        return Ok(());
    }
    if feed == Feed::Deribit {
        let channels: Vec<_> = group
            .iter()
            .map(|(id, _)| format!("ticker.{id}.100ms"))
            .collect();
        ws.send(Message::text(json!({"jsonrpc":"2.0","id":1,"method":"public/subscribe","params":{"channels":channels}}).to_string()))?;
    } else {
        ws.send(Message::text(
            json!({"action":"auth","params":key.context("缺少密钥")?}).to_string(),
        ))?;
    }
    let mut subscribed = false;
    while weak.strong_count() > 0 {
        let Message::Text(raw) = ws.read()? else {
            continue;
        };
        ensure!(raw.len() <= 2_097_152, "行情数据过大");
        let data: Value = serde_json::from_str(&raw)?;
        if feed == Feed::Deribit {
            ensure!(data.get("error").is_none(), "订阅失败");
            if data["method"] == "subscription" {
                deribit(&data["params"]["data"], group, weak);
            }
        } else if let Some(batch) = data.as_array() {
            for r in batch {
                if r["ev"] == "status" {
                    ensure!(
                        r["status"] != "auth_failed" && r["status"] != "error",
                        "未获授权"
                    );
                    if !subscribed && r["status"] == "auth_success" {
                        let ids = group
                            .iter()
                            .map(|(id, _)| format!("Q.{id}"))
                            .collect::<Vec<_>>()
                            .join(",");
                        ws.send(Message::text(
                            json!({"action":"subscribe","params":ids}).to_string(),
                        ))?;
                        subscribed = true;
                    }
                } else if subscribed && r["ev"] == "Q" {
                    if let (Some((_, q)), Some(px), Some(ms)) = (
                        group.iter().find(|(id, _)| r["sym"] == **id),
                        midpoint(r),
                        r["t"].as_i64(),
                    ) {
                        update(weak, q, ms, px)
                    }
                }
            }
        }
    }
    Ok(())
}
fn run(feed: Feed, group: Watch, weak: Weak<Mutex<Cache>>, key: Option<Zeroizing<String>>) {
    let mut retry = 1;
    while weak.strong_count() > 0 {
        let start = Instant::now();
        let result = if feed == Feed::China {
            super::china::poll(
                &group,
                |q, ms, px| update(&weak, q, ms, px),
                || weak.strong_count() > 0,
            )
        } else if feed == Feed::Taiwan {
            taiwan(&group, &weak)
        } else {
            socket(feed, &group, &weak, key.as_ref().map(|v| v.as_str()))
        };
        if result.is_err() {
            if let Some(shared) = weak.upgrade() {
                if let Ok(mut cache) = shared.lock() {
                    for (_, q) in &group {
                        cache.ticks.remove(&q.key());
                        cache.errors.insert(
                            q.key(),
                            if feed.public() {
                                "实时行情断开，正在重连"
                            } else {
                                "正在重连，请检查密钥及实时数据权限"
                            },
                        );
                    }
                }
            }
            if feed == Feed::Deribit {
                for (id, _) in &group {
                    if weak.strong_count() == 0 {
                        return;
                    }
                    if let Ok(data) = get(
                        &format!(
                            "https://www.deribit.com/api/v2/public/ticker?instrument_name={id}"
                        ),
                        None,
                    ) {
                        deribit(&data["result"], &group, &weak);
                    }
                }
            }
            retry = if start.elapsed() > Duration::from_secs(10) {
                1
            } else {
                (retry * 2).min(16)
            };
        } else {
            retry = 1
        }
        thread::sleep(Duration::from_secs(retry));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_and_reordered_ticks_and_replaced_subscriptions_are_ignored() {
        let s = Stream::default();
        let weak = Arc::downgrade(&s.cache);
        let ms = chrono::Utc::now().timestamp_millis();
        let q = Quote {
            venue: Venue::Deribit,
            root: "BTC".into(),
            symbol: "BTC_USDC-25DEC27".into(),
            product: Product::Future,
            face: D::ONE,
            price: 100.into(),
            strike: D::ZERO,
            expiry: now() + 600,
            fx: D::ONE,
            at: ms / 1000,
        };
        assert!(!s.fresh(&q));
        update(&weak, &q, ms - 3100, 100.into());
        update(&weak, &q, ms + 6000, 100.into());
        assert!(s.prices().is_empty());
        update(&weak, &q, ms, 100.into());
        update(&weak, &q, ms - 5, 90.into());
        assert!(s.fresh(&q));
        update(&weak, &q, ms + 1, 120.into());
        assert!(!s.fresh(&q));
        drop(s);
        assert!(weak.upgrade().is_none());
    }
    #[test]
    fn exact_realtime_contract_and_source_clock() {
        assert_eq!(midpoint(&json!({"bp":14,"ap":15})), Some(D::new(145, 1)));
        assert!(midpoint(&json!({"bp":16,"ap":15})).is_none());
        assert!(midpoint(&json!({"ap":15})).is_none());
        let stamp = tw_time(&json!({"CDate":"20261229","CTime":"004549"})).unwrap();
        assert_eq!(
            DateTime::from_timestamp(stamp, 0).unwrap().to_string(),
            "2026-12-29 16:45:49 UTC"
        );
        let mut q = Quote {
            venue: Venue::Taifex,
            root: "TXO".into(),
            symbol: "TXO-202701-38800-C".into(),
            product: Product::Call,
            face: 50.into(),
            price: 125.into(),
            strike: 38800.into(),
            expiry: 1800423000,
            fx: 32.into(),
            at: 1798500000,
        };
        assert_eq!(wire_symbol(&q).unwrap(), "TXO38800A7-N");
        q.product = Product::Put;
        assert_eq!(wire_symbol(&q).unwrap(), "TXO38800M7-N");
    }
    #[test]
    #[ignore = "Public live quote only"]
    fn live_mark() {
        let q = super::super::fetch(Venue::Deribit, Product::Future, "", Default::default())
            .unwrap()
            .remove(0);
        let mut s = Stream::default();
        s.configure(vec![q], None);
        for _ in 0..80 {
            thread::sleep(Duration::from_millis(250));
            if let Some(t) = s.prices().first() {
                assert!(s.fresh(t));
                return;
            }
        }
        panic!("未收到实时标记价")
    }
}
