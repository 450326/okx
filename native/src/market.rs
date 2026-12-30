use crate::book::{number, Kind};
use anyhow::{bail, ensure, Context, Result};
use rust_decimal::Decimal as D;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as V};
use std::{
    io::Read,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
        Arc,
    },
    time::Duration,
};
use tungstenite::{stream::MaybeTlsStream, Message};

pub const BARS: [&str; 7] = ["1m", "5m", "15m", "30m", "1H", "4H", "1D"];
pub(crate) const BAR_SECONDS: [i64; 7] = [60, 300, 900, 1800, 3600, 14400, 86400];
pub mod ashare;
pub const ASHARE: usize = 5;
pub const READ_ONLY: &str = "A 股仅支持本地模拟交易";
pub const SOURCES: [&str; 6] = [
    "OKX 永续",
    "OKX 现货",
    "Binance",
    "Coinbase",
    "预测市场",
    "A 股",
];
pub const OKX: &str = "https://www.okx.com";
pub fn client() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(12))
        .build()
}
#[derive(Debug)]
pub(crate) struct HttpStatus(pub u16);
impl std::fmt::Display for HttpStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self.0 {
            401 => "请检查登录信息或验证码",
            403 => "没有权限或邮箱尚未验证",
            409 => "账户信息冲突",
            429 => "操作过于频繁，请稍后重试",
            _ => "请检查服务和权限",
        };
        write!(f, "HTTP {} · {message}", self.0)
    }
}
impl std::error::Error for HttpStatus {}
pub fn response(r: ureq::Request, body: Option<&str>) -> Result<V> {
    let reply = match body {
        Some(text) => r.set("Content-Type", "application/json").send_string(text),
        None => r.call(),
    };
    let res = match reply {
        Ok(v) => v,
        Err(ureq::Error::Status(code, _)) => bail!(HttpStatus(code)),
        Err(ureq::Error::Transport(_)) => bail!("网络连接失败，请检查网络与证书"),
    };
    ensure!(res.status() / 100 == 2, "服务未返回成功状态");
    let v: V = serde_json::from_reader(res.into_reader().take(12 * 1024 * 1024))
        .context("数据格式不匹配")?;
    if let Some(code) = v.get("code") {
        ensure!(
            code == "0" || code == 0,
            "接口返回错误 {} · {}",
            s(code),
            s(&v["message"])
        );
    }
    Ok(v)
}
fn get(url: &str) -> Result<V> {
    static HTTP: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    response(HTTP.get_or_init(client).get(url), None)
}
pub(crate) fn spot_ask(id: &str) -> Result<D> {
    let data = get(&format!(
        "{OKX}/api/v5/market/ticker?instId={}",
        encoded(id)
    ))?;
    let row = &data["data"][0];
    ensure!(
        row["instId"] == id && row["instType"] == "SPOT",
        "现货行情不匹配"
    );
    number(&s(&row["askPx"])).context("当前暂无有效卖价")
}
pub(crate) fn protection_quote(id: &str, qty: D) -> Result<(D, D)> {
    let param = encoded(id);
    let spec = get(&format!(
        "{OKX}/api/v5/public/instruments?instType=SWAP&instId={param}"
    ))?;
    let row = &spec["data"][0];
    let lot = dec(&row["lotSz"]);
    let min = dec(&row["minSz"]);
    ensure!(
        row["instId"] == id
            && row["state"] == "live"
            && min > D::ZERO
            && qty >= min
            && lot > D::ZERO
            && (qty % lot).is_zero(),
        "合约不可交易或张数不符合最小量和精度"
    );
    Ok((latest_swap_price(id)?, dec(&row["tickSz"])))
}
pub(crate) fn latest_swap_price(id: &str) -> Result<D> {
    let param = encoded(id);
    let quote = get(&format!("{OKX}/api/v5/market/ticker?instId={param}"))?;
    let q = &quote["data"][0];
    let ts = s(&q["ts"]).parse::<i64>().context("行情时间无效")?;
    ensure!(
        q["instId"] == id && chrono::Utc::now().timestamp_millis().abs_diff(ts) < 10000,
        "交易所报价过期"
    );
    Ok(dec(&q["last"]))
}
pub(crate) fn usd_cny() -> Result<D> {
    let agent = client();
    let rate = |url: &str, primary: bool| -> Result<D> {
        let data = response(agent.get(url).timeout(Duration::from_secs(6)), None)?;
        let stamp = if primary {
            ensure!(
                data["base_code"] == "USD" && data["result"] == "success",
                "汇率数据不匹配"
            );
            data["time_last_update_unix"]
                .as_i64()
                .context("汇率时间无效")?
        } else {
            ensure!(
                data["base"] == "USD" && data["amount"].as_f64() == Some(1.),
                "汇率数据不匹配"
            );
            chrono::NaiveDate::parse_from_str(&s(&data["date"]), "%Y-%m-%d")?
                .and_hms_opt(0, 0, 0)
                .context("汇率时间无效")?
                .and_utc()
                .timestamp()
        };
        let rate = dec(&data["rates"]["CNY"]);
        let now = crate::book::now();
        ensure!(
            (now - 7 * 86400..=now + 300).contains(&stamp)
                && (D::ONE..=D::from(100)).contains(&rate),
            "汇率数据不可用"
        );
        Ok(rate)
    };
    rate("https://open.er-api.com/v6/latest/USD", true).or_else(|_| {
        rate(
            "https://api.frankfurter.dev/v1/latest?base=USD&symbols=CNY",
            false,
        )
    })
}
pub fn s(v: &V) -> String {
    match v {
        V::String(a) => a.clone(),
        V::Number(a) => a.to_string(),
        _ => String::new(),
    }
}
pub fn dec(v: &V) -> D {
    s(v).parse().unwrap_or_default()
}
fn float(v: &V) -> f64 {
    s(v).parse().unwrap_or(0.)
}
fn list(v: &V) -> Result<&Vec<V>> {
    v.as_array().context("没有可用数据")
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tick {
    pub key: String,
    pub label: String,
    pub price: D,
    pub change: f64,
    // Quote-currency turnover is distinct from raw volume (contracts on OKX swaps).
    pub volume: f64,
    #[serde(default)]
    pub units: Option<f64>,
    pub source: usize,
}
impl Tick {
    pub fn symbol(&self) -> &str {
        self.key.split_once(':').map_or(&self.key, |x| x.1)
    }
    pub fn kind(&self) -> Kind {
        match self.source {
            1 | 3 | ASHARE => Kind::Spot,
            4 => Kind::Event,
            _ => Kind::Swap,
        }
    }
}
pub fn encoded(v: &str) -> String {
    url::form_urlencoded::byte_serialize(v.as_bytes()).collect()
}
#[derive(Clone, Copy, Debug)]
pub struct ContractRule {
    pub face: D,
    pub step: D,
    pub minimum: D,
}
#[derive(Debug, Clone, Copy)]
pub(crate) struct SpotRule {
    pub step: D,
    pub minimum: D,
    pub tick: D,
}
impl SpotRule {
    pub fn check(&self, qty: D, limit: Option<D>) -> Result<()> {
        ensure!(
            qty >= self.minimum && (qty % self.step).is_zero(),
            "现货最少 {}，数量步长 {}",
            self.minimum,
            self.step
        );
        if let Some(price) = limit {
            ensure!(
                price > D::ZERO && (price % self.tick).is_zero(),
                "现货价格步长 {}",
                self.tick
            );
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct SpotCatalog {
    pub classes: std::collections::HashMap<String, bool>,
    pub cash: std::collections::HashMap<String, SpotRule>,
}
pub(crate) fn spot_catalog(rows: &[V]) -> SpotCatalog {
    let mut catalog = SpotCatalog::default();
    for r in rows {
        let id = s(&r["instId"]);
        let base = s(&r["baseCcy"]);
        let category = s(&r["instCategory"]);
        if r["instType"] != "SPOT"
            || r["state"] != "live"
            || r["quoteCcy"] != "USDT"
            || id != format!("{base}-USDT")
            || !matches!(category.as_str(), "1" | "3")
        {
            continue;
        }
        let stock = category == "3";
        catalog.classes.insert(id.clone(), stock);
        // An X prefix alone is not a stock classification (XRP, XLM, ...).
        let supported = if stock {
            base.starts_with('X')
        } else {
            crate::chain::cash_coin(&base)
        };
        if supported
            && base.len() > 1
            && base
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            if let (Ok(step), Ok(minimum), Ok(tick)) = (
                number(&s(&r["lotSz"])),
                number(&s(&r["minSz"])),
                number(&s(&r["tickSz"])),
            ) {
                catalog.cash.insert(
                    id,
                    SpotRule {
                        step,
                        minimum,
                        tick,
                    },
                );
            }
        }
    }
    catalog
}
pub(crate) fn spot_instruments() -> Result<SpotCatalog> {
    let data = get(&format!("{OKX}/api/v5/public/instruments?instType=SPOT"))?;
    let catalog = spot_catalog(list(&data["data"])?);
    ensure!(!catalog.classes.is_empty(), "未获取现货分类");
    Ok(catalog)
}

pub struct ContractCatalog {
    pub classes: std::collections::HashMap<String, bool>,
    pub rules: std::collections::HashMap<String, ContractRule>,
}
pub fn instruments() -> Result<ContractCatalog> {
    let data = get(&format!("{OKX}/api/v5/public/instruments?instType=SWAP"))?;
    let classes = instrument_classes(list(&data["data"])?);
    ensure!(!classes.is_empty(), "未获取合约分类");
    let rules = contract_rules(list(&data["data"])?);
    Ok(ContractCatalog { classes, rules })
}
fn contract_rules(rows: &[V]) -> std::collections::HashMap<String, ContractRule> {
    rows.iter()
        .filter_map(|row| {
            let id = row["instId"].as_str()?;
            let rule = ContractRule {
                face: number(row["ctVal"].as_str()?).ok()?,
                step: number(row["lotSz"].as_str()?).ok()?,
                minimum: number(row["minSz"].as_str()?).ok()?,
            };
            let multiplier = s(&row["ctMult"]);
            (row["state"] == "live"
                && row["ctType"] == "linear"
                && row["settleCcy"] == "USDT"
                && id.split('-').next() == row["ctValCcy"].as_str()
                && (multiplier.is_empty() || dec(&row["ctMult"]) == D::ONE)
                && id.ends_with("-USDT-SWAP"))
            .then(|| (id.to_owned(), rule))
        })
        .collect()
}
fn instrument_classes(rows: &[V]) -> std::collections::HashMap<String, bool> {
    rows.iter()
        .filter_map(|inst| {
            let id = inst["instId"].as_str()?;
            let category = s(&inst["instCategory"]);
            (id.ends_with("-USDT-SWAP")
                && inst["ctType"] == "linear"
                && matches!(category.as_str(), "1" | "3"))
            .then(|| (id.to_owned(), category == "3"))
        })
        .collect()
}

#[cfg(test)]
#[test]
fn only_live_linear_base_contracts_supply_order_sizes() {
    let mut row = json!({"instId":"BTC-USDT-SWAP","ctType":"linear","state":"live",
        "settleCcy":"USDT","ctValCcy":"BTC","ctMult":"1","ctVal":"0.01","lotSz":"0.25","minSz":"0.5"});
    let rule = contract_rules(std::slice::from_ref(&row))["BTC-USDT-SWAP"];
    assert_eq!(
        (rule.face, rule.step, rule.minimum),
        (D::new(1, 2), D::new(25, 2), D::new(5, 1))
    );
    for (field, bad) in [
        ("ctMult", "2"),
        ("state", "suspend"),
        ("ctValCcy", "USD"),
        ("ctVal", "0"),
        ("lotSz", ""),
        ("minSz", "-1"),
    ] {
        let saved = row[field].take();
        row[field] = json!(bad);
        assert!(contract_rules(std::slice::from_ref(&row)).is_empty());
        row[field] = saved;
    }
}

#[cfg(test)]
#[test]
fn classifies_okx_linear_instruments_by_metadata() {
    let rows = json!([
        {"instId":"BTC-USDT-SWAP","ctType":"linear","instCategory":"1"},
        {"instId":"AAPL-USDT-SWAP","ctType":"linear","instCategory":"3"},
        {"instId":"UNKNOWN-USDT-SWAP","ctType":"linear"},
        {"instId":"OTHER-USDT-SWAP","ctType":"linear","instCategory":"4"},
        {"instId":"ETH-USD-SWAP","ctType":"inverse","instCategory":"1"}
    ]);
    let classes = instrument_classes(rows.as_array().unwrap());
    assert_eq!(classes.len(), 2);
    assert!(classes["AAPL-USDT-SWAP"]);
    assert!(!classes["BTC-USDT-SWAP"]);
}

pub fn quotes(src: usize) -> Result<Vec<Tick>> {
    if src == ASHARE {
        return ashare::quotes();
    }
    let mut out = Vec::new();
    let mut add = |id: String, label: String, price: D, open: D, vol: f64, units: Option<f64>| {
        if !id.is_empty() && number(&price.to_string()).is_ok() {
            let change = if open > D::ZERO {
                ((price - open) / open * D::from(100))
                    .round_dp(2)
                    .to_string()
                    .parse()
                    .unwrap_or(0.)
            } else {
                0.
            };
            out.push(Tick {
                key: format!("{src}:{id}"),
                label,
                price,
                change,
                volume: if vol.is_finite() && vol >= 0. {
                    vol
                } else {
                    0.
                },
                units: units.filter(|v| v.is_finite() && *v >= 0.),
                source: src,
            });
        }
    };
    match src {
        0 | 1 => {
            let kind = if src == 0 { "SWAP" } else { "SPOT" };
            let data = get(&format!("{OKX}/api/v5/market/tickers?instType={kind}"))?;
            for t in list(&data["data"])? {
                let id = s(&t["instId"]);
                if !id.ends_with(if src == 0 { "-USDT-SWAP" } else { "-USDT" }) {
                    continue;
                }
                let label = id.trim_end_matches("-SWAP").replace('-', "/");
                add(
                    id,
                    label,
                    dec(&t["last"]),
                    dec(&t["open24h"]),
                    float(&t["volCcy24h"]) * if src == 0 { float(&t["last"]) } else { 1. },
                    s(&t["vol24h"]).parse().ok(),
                );
            }
        }
        2 => {
            for t in list(&get("https://fapi.binance.com/fapi/v1/ticker/24hr")?)? {
                let id = s(&t["symbol"]);
                if let Some(prefix) = id.strip_suffix("USDT") {
                    add(
                        id.clone(),
                        format!("{prefix}/USDT"),
                        dec(&t["lastPrice"]),
                        dec(&t["openPrice"]),
                        float(&t["quoteVolume"]),
                        s(&t["volume"]).parse().ok(),
                    );
                }
            }
        }
        3 => {
            let data=get("https://api.coinbase.com/api/v3/brokerage/market/products?product_type=SPOT&limit=500")?;
            for t in list(&data["products"])? {
                let id = s(&t["product_id"]);
                if !id.ends_with("-USD") {
                    continue;
                }
                let price = dec(&t["price"]);
                let ratio = D::ONE + dec(&t["price_percentage_change_24h"]) / D::from(100);
                add(
                    id.clone(),
                    id.replace('-', "/"),
                    price,
                    if ratio > D::ZERO {
                        price / ratio
                    } else {
                        price
                    },
                    float(&t["volume_24h"]) * float(&t["price"]),
                    s(&t["volume_24h"]).parse().ok(),
                );
            }
        }
        4 => {
            let data=get("https://gamma-api.polymarket.com/markets?active=true&closed=false&order=volume24hr&ascending=false&limit=60")?;
            for t in list(&data)? {
                let parse = |name: &str| {
                    serde_json::from_str::<Vec<String>>(&s(&t[name])).unwrap_or_default()
                };
                let ids = parse("clobTokenIds");
                let prices = parse("outcomePrices");
                let outcomes = parse("outcomes");
                for (i, id) in ids.iter().enumerate() {
                    let Some(price) = prices.get(i).and_then(|v| v.parse().ok()) else {
                        continue;
                    };
                    let name = outcomes.get(i).map(String::as_str).unwrap_or("?");
                    add(
                        id.clone(),
                        format!("{} · {}", name, s(&t["question"])),
                        price,
                        price,
                        float(&t["volume24hr"]),
                        None,
                    );
                }
            }
        }
        _ => bail!("未知市场"),
    }
    ensure!(!out.is_empty(), "暂无有效报价");
    out.sort_by(|a, b| b.volume.total_cmp(&a.volume));
    Ok(out)
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bar {
    pub ts: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}
pub fn candles(t: &Tick, period: usize) -> Result<Vec<Bar>> {
    if t.source == ASHARE {
        return ashare::candles(t.symbol(), period);
    }
    let bar = BARS.get(period).context("无效的 K 线周期")?;
    let secs = BAR_SECONDS[period];
    let id = encoded(t.symbol());
    let url = match t.source {
        0 | 1 => format!("{OKX}/api/v5/market/candles?instId={id}&bar={bar}&limit=200"),
        2 => format!(
            "https://fapi.binance.com/fapi/v1/klines?symbol={id}&interval={}&limit=200",
            bar.to_lowercase()
        ),
        3 => format!(
            "https://api.exchange.coinbase.com/products/{id}/candles?granularity={}",
            match secs {
                1800 => 900,
                14400 => 3600,
                _ => secs,
            }
        ),
        _ => format!(
            "https://data-api.polymarket.com/v2/prices-history?token_id={id}&start={}&fidelity={}",
            crate::book::now() - secs * 200,
            bar.to_lowercase()
        ),
    };
    let data = get(&url)?;
    let rows = match t.source {
        0 | 1 => list(&data["data"])?,
        4 => list(&data["data"])?,
        _ => list(&data)?,
    };
    let mut bars: Vec<Bar> = rows
        .iter()
        .map(|x| match t.source {
            3 => Bar {
                ts: float(&x[0]) as i64,
                low: float(&x[1]),
                high: float(&x[2]),
                open: float(&x[3]),
                close: float(&x[4]),
                volume: float(&x[5]),
            },
            4 => {
                let p = float(&x["price"]);
                Bar {
                    ts: float(&x["timestamp"]) as i64,
                    low: p,
                    high: p,
                    open: p,
                    close: p,
                    volume: 0.,
                }
            }
            _ => Bar {
                ts: float(&x[0]) as i64 / 1000,
                open: float(&x[1]),
                high: float(&x[2]),
                low: float(&x[3]),
                close: float(&x[4]),
                volume: float(&x[5]),
            },
        })
        .filter(|b| b.close > 0. && b.low > 0. && b.high >= b.low && b.ts > 0)
        .collect();
    bars.sort_by_key(|b| b.ts);
    bars.dedup_by_key(|b| b.ts);
    let mut result: Vec<Bar> = Vec::new();
    for mut b in bars {
        if t.source >= 3 {
            b.ts = b.ts / secs * secs;
            if let Some(last) = result.last_mut().filter(|p| p.ts == b.ts) {
                last.high = last.high.max(b.high);
                last.low = last.low.min(b.low);
                last.close = b.close;
                last.volume += b.volume;
                continue;
            }
        }
        result.push(b);
    }
    ensure!(!result.is_empty(), "没有可用 K 线");
    Ok(result)
}
pub type Level = (String, String, String, String);
pub fn depth(t: &Tick) -> Result<Vec<Level>> {
    if t.source == ASHARE {
        return Ok(ashare::depth(t.symbol()));
    }
    let id = encoded(t.symbol());
    let url = match t.source {
        0 | 1 => format!("{OKX}/api/v5/market/books?instId={id}&sz=8"),
        2 => format!("https://fapi.binance.com/fapi/v1/depth?symbol={id}&limit=10"),
        3 => format!("https://api.exchange.coinbase.com/products/{id}/book?level=2"),
        _ => format!("https://clob.polymarket.com/book?token_id={id}"),
    };
    let data = get(&url)?;
    let book = if t.source <= 1 {
        &data["data"][0]
    } else {
        &data
    };
    let bids = list(&book["bids"])?;
    let asks = list(&book["asks"])?;
    let mut rows = vec![];
    for i in 0..bids.len().min(asks.len()).min(6) {
        if t.source == 4 {
            let b = &bids[bids.len() - 1 - i];
            let a = &asks[asks.len() - 1 - i];
            rows.push((s(&b["price"]), s(&b["size"]), s(&a["price"]), s(&a["size"])));
        } else {
            rows.push((
                s(&bids[i][0]),
                s(&bids[i][1]),
                s(&asks[i][0]),
                s(&asks[i][1]),
            ));
        }
    }
    Ok(rows)
}
pub fn subscribe(tick: Tick, epoch: Arc<AtomicU64>, tag: u64, tx: Sender<(String, D)>) {
    if tick.source > 2 {
        return;
    }
    std::thread::spawn(move || {
        let binance = tick.source == 2;
        let endpoint = if binance {
            format!(
                "wss://fstream.binance.com/ws/{}@ticker",
                tick.symbol().to_lowercase()
            )
        } else {
            String::from("wss://ws.okx.com/ws/v5/public")
        };
        while epoch.load(Ordering::Relaxed) == tag {
            let connect = || -> Result<()> {
                let (mut ws, _) = tungstenite::connect(endpoint.as_str())?;
                if let MaybeTlsStream::Rustls(s) = ws.get_ref() {
                    s.get_ref()
                        .set_read_timeout(Some(Duration::from_secs(15)))?;
                }
                if !binance {
                    ws.send(Message::text(json!({"op":"subscribe","args":[{"channel":"tickers","instId":tick.symbol()}]}).to_string()))?;
                }
                while epoch.load(Ordering::Relaxed) == tag {
                    if let Message::Text(m) = ws.read()? {
                        let Ok(v) = serde_json::from_str::<V>(&m) else {
                            continue;
                        };
                        let val = if binance {
                            &v["c"]
                        } else {
                            &v["data"][0]["last"]
                        };
                        if let Ok(price) = number(&s(val)) {
                            tx.send((tick.key.clone(), price))?;
                        }
                    }
                }
                Ok(())
            };
            let _ = connect();
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}
