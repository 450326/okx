//! Public market discovery. Indicative prices have no path into the paper order book.
use super::{
    china,
    feeds::{get, price, third, us_day},
    valid_price, valid_symbol, Product, Quote, Venue, D,
};
use crate::{
    book::{now, number},
    market::s,
};
use anyhow::{ensure, Context, Result};
use chrono::{Datelike, NaiveDate, Weekday};
use serde_json::Value as V;
use zeroize::Zeroizing;

const EMPTY: &str = "没有有效报价，请检查品种、行情时间或数据权限";
const EM: &str = "https://push2.eastmoney.com/api/qt";
const FIELDS: &str = "f2,f5,f12,f13,f14,f124,f161,f301,f331,f332,f333";
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Market {
    Crypto,
    Taiwan,
    Overseas,
    Massive,
    #[default]
    All,
    Index,
    Goods,
    Funds,
    Us,
}
impl Market {
    pub fn sources(self, product: Product) -> Vec<Self> {
        use Market::*;
        match self {
            All => {
                let mut markets = vec![Index, Goods, Funds, Taiwan, Us, Crypto];
                if product == Product::Future {
                    markets.push(Overseas)
                }
                markets
            }
            Overseas if product == Product::Future => vec![Us, Overseas],
            Overseas => vec![Us],
            other => vec![other],
        }
    }
    pub fn title(self, product: Product) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Index => "中金所",
            Self::Goods => "商品",
            Self::Funds if product == Product::Future => "国债",
            Self::Funds => "沪深ETF",
            Self::Crypto => "Deribit",
            Self::Taiwan => "台期所",
            Self::Us if product == Product::Future => "CME",
            Self::Us => "美股期权",
            Self::Overseas => "海外",
            Self::Massive => "Massive",
        }
    }
    fn exchanges(self, p: Product) -> &'static [i64] {
        match (self, p) {
            (Self::Index | Self::Funds, Product::Future) => &[220],
            (Self::Index, _) => &[221],
            (Self::Goods, Product::Future) => &[113, 114, 115, 142, 225],
            (Self::Goods, _) => &[140, 141, 151, 163, 226],
            (Self::Funds, _) => &[10, 12],
            (Self::Overseas, Product::Future) => &[101, 102, 103, 104, 109, 110, 112],
            _ => &[],
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Reference {
    pub key: String,
    pub symbol: String,
    pub name: String,
    pub exchange: &'static str,
    pub unit: &'static str,
    pub price: D,
    pub at: i64,
    pub underlying: String,
    pub us_query: Option<String>,
}
#[derive(Default)]
pub(crate) struct Batch {
    pub quotes: Vec<Quote>,
    pub references: Vec<Reference>,
    pub more: bool,
}
impl From<Vec<Quote>> for Batch {
    fn from(quotes: Vec<Quote>) -> Self {
        Self {
            quotes,
            ..Default::default()
        }
    }
}

pub(crate) fn fetch(
    m: Market,
    product: Product,
    input: &str,
    page: usize,
    key: Zeroizing<String>,
) -> Result<Batch> {
    let venue = match m {
        Market::Crypto => Venue::Deribit,
        Market::Taiwan => Venue::Taifex,
        Market::Massive => Venue::Massive,
        Market::Us if product == Product::Future => Venue::Cme,
        Market::Us => return us_options(input, product),
        _ => return public(m, product, input.trim(), page),
    };
    Ok(super::fetch(venue, product, input, key)?.into())
}

fn exchange(m: i64) -> Option<(&'static str, &'static str)> {
    Some(match m {
        220 | 221 => ("中金所", "CNY"),
        10 => ("上交所", "CNY"),
        12 => ("深交所", "CNY"),
        113 | 151 => ("上期所", "CNY"),
        114 | 140 => ("大商所", "CNY"),
        115 | 141 => ("郑商所", "CNY"),
        142 | 163 => ("上期能源", "CNY"),
        225 | 226 => ("广期所", "CNY"),
        101 => ("COMEX", "USD"),
        102 => ("NYMEX", "USD"),
        103 => ("CBOT", "原单位"),
        104 => ("SGX", "原单位"),
        109 => ("LME", "原单位"),
        110 => ("BMD", "原单位"),
        112 => ("ICE", "原单位"),
        _ => return None,
    })
}
pub(super) fn lookup(ids: &[String]) -> Result<Vec<V>> {
    ensure!(
        !ids.is_empty() && ids.len() <= 50 && ids.iter().all(|id| valid_symbol(id)),
        EMPTY
    );
    let url = format!(
        "{EM}/ulist.np/get?fltt=2&invt=2&secids={}&fields={FIELDS}",
        ids.join(",")
    );
    let mut data = get(&url, None)?;
    let rows = data["data"]["diff"].as_array_mut().context(EMPTY)?;
    Ok(rows
        .drain(..)
        .filter(|r| ids.contains(&format!("{}.{}", r["f13"], s(&r["f12"]))))
        .collect())
}
fn search(m: Market, p: Product, input: &str) -> Result<Vec<V>> {
    ensure!(input.chars().count() <= 40, "请输入品种代码");
    let markets = m.exchanges(p);
    let url = url::Url::parse_with_params(
        "https://searchapi.eastmoney.com/api/suggest/get",
        &[("input", input), ("type", "14"), ("count", "100")],
    )?;
    let data = get(url.as_str(), None)?;
    let ids = data["QuotationCodeTable"]["Data"]
        .as_array()
        .context(EMPTY)?
        .iter()
        .filter_map(|r| {
            let market = r["MktNum"].as_str()?.parse::<i64>().ok()?;
            let code = r["Code"].as_str()?;
            if p != Product::Future
                && !r["Name"]
                    .as_str()?
                    .contains(if p == Product::Call { '购' } else { '沽' })
            {
                return None;
            }
            (markets.contains(&market) && valid_symbol(code)).then(|| format!("{market}.{code}"))
        })
        .collect::<Vec<_>>();
    ensure!(!ids.is_empty(), EMPTY);
    let mut result = Vec::new();
    for batch in ids.chunks(50) {
        result.extend(lookup(batch)?)
    }
    Ok(result)
}

// The exchange directory and contract quote services can fail independently.
// Only use returned prices, never estimates for an expected month or strike.
fn fallback(m: Market, p: Product, input: &str) -> Result<Vec<V>> {
    let today = chrono::Utc::now().date_naive();
    if p == Product::Future {
        let mut ids = Vec::new();
        if matches!(m, Market::Index | Market::Funds) {
            for i in 0..=9 {
                let month = today
                    .checked_add_months(chrono::Months::new(i))
                    .context(EMPTY)?;
                if month.month() % 3 != 0 && (m == Market::Funds || i > 2) {
                    continue;
                }
                for root in if m == Market::Index {
                    ["IF", "IH", "IC", "IM"]
                } else {
                    ["T", "TF", "TS", "TL"]
                } {
                    ids.push(format!("220.{root}{}", month.format("%y%m")));
                }
            }
        } else {
            let codes = if m == Market::Overseas {
                "101.GC00Y 101.SI00Y 101.HG00Y 102.CL00Y 102.NG00Y 102.PL00Y 102.PA00Y 112.B00Y 103.ZC00Y 103.ZW00Y 103.ZS00Y 103.ZL00Y 103.ZM00Y 103.TY00Y 109.LLDT 110.MPM00Y 104.TF00Y"
            } else {
                "113.aum 113.agm 113.cum 113.alm 113.rbm 113.rum 113.nim 113.snm 113.znm 113.bum 113.hcm 113.aom 114.im 114.jm 114.jmm 114.mm 114.ym 114.cm 114.pm 114.lhm 114.pgm 114.vm 114.lm 114.egm 115.TAm 115.MAm 115.SRm 115.CFm 115.FGm 115.SAm 115.RMm 115.OIm 115.APm 142.scm 142.nrm 142.lum 142.ecm 225.lcm 225.sim 225.psm"
            };
            ids.extend(codes.split_whitespace().map(str::to_owned));
        }
        return lookup(&ids);
    }
    let side = if p == Product::Call { '购' } else { '沽' };
    let mut rows = Vec::new();
    let words = match m {
        Market::Index => vec!["IO".to_owned(), "MO".to_owned(), "HO".to_owned()],
        Market::Funds => {
            let prefix = match input {
                "510050" => "50ETF",
                "510300" => "300ETF",
                "510500" => "500ETF",
                "588000" => "科创50",
                "588080" => "科创板50",
                "159901" => "深证100ETF",
                "159915" => "创业板ETF",
                "159919" => "沪深300ETF",
                "159922" => "中证500ETF",
                _ => "",
            };
            if prefix.is_empty() {
                vec![format!("50ETF{side}"), format!("创业板ETF{side}")]
            } else {
                vec![format!("{prefix}{side}")]
            }
        }
        _ => vec!["原油".to_owned(), "豆粕".to_owned(), "沪金".to_owned()],
    };
    for word in words {
        if let Ok(batch) = search(m, p, &word) {
            rows.extend(batch)
        }
    }
    if !input.is_empty() {
        rows.retain(|r| r["f331"] == input)
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r["f5"].as_i64().unwrap_or(0)));
    ensure!(!rows.is_empty(), EMPTY);
    Ok(rows)
}
fn public(m: Market, product: Product, input: &str, page: usize) -> Result<Batch> {
    let markets = m.exchanges(product);
    ensure!(!markets.is_empty() && (1..=1000).contains(&page), EMPTY);
    let etf = m == Market::Funds
        && product != Product::Future
        && input.len() == 6
        && input.bytes().all(|c| c.is_ascii_digit());
    let (rows, more) = if !input.is_empty() && !etf {
        (search(m, product, input)?, false)
    } else {
        let fs = if etf {
            format!(
                "m:{}+c:{input}",
                if input.starts_with('5') { 10 } else { 12 }
            )
        } else {
            markets
                .iter()
                .map(|id| format!("m:{id}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        let url=format!("{EM}/clist/get?pn={page}&pz=100&fltt=2&invt=2&np=1&fid=f5&po=1&fs={fs}&fields={FIELDS}");
        let list = || -> Result<(Vec<V>, bool)> {
            let mut v = get(&url, None)?;
            let total = v["data"]["total"].as_u64().context(EMPTY)?;
            let rows = std::mem::take(v["data"]["diff"].as_array_mut().context(EMPTY)?);
            ensure!(!rows.is_empty(), EMPTY);
            Ok((rows, total > page as u64 * 100))
        };
        match list() {
            Err(_) if page == 1 => (fallback(m, product, input)?, false),
            v => v?,
        }
    };
    let fx = if m == Market::Index || (m == Market::Funds && product != Product::Future) {
        china::rate()
    } else {
        None
    };
    let mut result = directory(m, product, &rows, fx, now());
    result.more = more;
    ensure!(
        more || !result.quotes.is_empty() || !result.references.is_empty(),
        EMPTY
    );
    Ok(result)
}

fn directory(m: Market, p: Product, rows: &[V], fx: Option<D>, t: i64) -> Batch {
    let mut out = Batch::default();
    for r in rows {
        let (Some(market), Some(id), Some(name), Some(at)) = (
            r["f13"].as_i64(),
            r["f12"].as_str(),
            r["f14"].as_str(),
            r["f124"].as_i64(),
        ) else {
            continue;
        };
        let Some((exchange, unit)) = exchange(market) else {
            continue;
        };
        let px = price(&r["f2"]);
        if !m.exchanges(p).contains(&market)
            || !valid_symbol(id)
            || name.is_empty()
            || name.len() > 120
            || name.chars().any(char::is_control)
            || !valid_price(px)
            || !(t - 7 * 86400..=t + 60).contains(&at)
        {
            continue;
        }
        if market == 220 {
            let root = id.trim_end_matches(|c: char| c.is_ascii_digit());
            if id.len() != root.len() + 4
                || !(match m {
                    Market::Index => matches!(root, "IF" | "IH" | "IC" | "IM"),
                    Market::Funds => matches!(root, "T" | "TF" | "TS" | "TL"),
                    _ => false,
                })
            {
                continue;
            }
        }
        if p != Product::Future && !name.contains(if p == Product::Call { '购' } else { '沽' }) {
            continue;
        }
        if let Some(q) = fx.and_then(|rate| china::parse(r, rate)) {
            if q.product == p && q.snapshot(t).is_ok() {
                out.quotes.push(q)
            }
            continue;
        }
        let underlying = match r["f331"].as_str() {
            Some(v) if valid_symbol(v) && v != "-" => v.to_owned(),
            _ => String::new(),
        };
        out.references.push(Reference {
            key: format!("EM:{market}:{id}"),
            symbol: id.to_owned(),
            name: name.to_owned(),
            exchange,
            unit,
            price: px,
            at,
            underlying,
            us_query: None,
        });
    }
    out
}

// Public US lookup is a discovery aid only. A Massive snapshot must confirm
// deliverables and a fresh subscription before a contract can be traded.
fn yahoo(symbol: &str) -> Result<V> {
    let url =
        format!("https://query1.finance.yahoo.com/v8/finance/chart/{symbol}?interval=1d&range=5d");
    let mut v = get(&url, None)?;
    let meta = v["chart"]["result"][0]["meta"].take();
    ensure!(meta["symbol"] == symbol && meta["currency"] == "USD", EMPTY);
    Ok(meta)
}
fn us_option(root: &str, day: NaiveDate, k: D, p: Product) -> Result<Reference> {
    let side = if p == Product::Call { 'C' } else { 'P' };
    ensure!(
        valid_price(k)
            && k < D::from(100000)
            && k.normalize().scale() <= 3
            && us_day(day, false) > now(),
        EMPTY
    );
    let symbol = format!(
        "{root}{}{side}{:0>8}",
        day.format("%y%m%d"),
        (k * D::from(1000)).normalize()
    );
    let meta = yahoo(&symbol)?;
    let at = meta["regularMarketTime"].as_i64().context(EMPTY)?;
    let px = price(&meta["regularMarketPrice"]);
    ensure!(
        meta["instrumentType"] == "OPTION"
            && meta["exchangeName"] == "OPR"
            && valid_price(px)
            && (now() - 604800..=now() + 60).contains(&at),
        EMPTY
    );
    Ok(Reference {
        key: format!("US:{symbol}"),
        name: format!("{root} {} {}", p.title(), k.normalize()),
        symbol,
        exchange: "OPR",
        unit: "USD",
        price: px,
        at,
        underlying: format!("{root} · {day}"),
        us_query: Some(format!("{root} {day} {}", k.normalize())),
    })
}
fn us_options(input: &str, p: Product) -> Result<Batch> {
    let input = input.trim().to_ascii_uppercase();
    let parts: Vec<_> = input.split_whitespace().collect();
    let roots = if parts.is_empty() {
        vec!["SPY", "QQQ", "AAPL"]
    } else {
        ensure!(
            (1..=6).contains(&parts[0].len()) && parts[0].bytes().all(|v| v.is_ascii_uppercase()),
            "请输入品种代码"
        );
        vec![parts[0]]
    };
    let mut out = Batch::default();
    if parts.len() > 1 {
        ensure!(parts.len() == 3, "例如 SPY 2027-03-19 600");
        let day =
            NaiveDate::parse_from_str(parts[1], "%Y-%m-%d").context("例如 SPY 2027-03-19 600")?;
        out.references
            .push(us_option(parts[0], day, number(parts[2])?, p)?);
    } else {
        let t = now();
        let today = chrono::DateTime::from_timestamp(t, 0)
            .context(EMPTY)?
            .date_naive();
        let day = (0..=1)
            .filter_map(|i| today.checked_add_months(chrono::Months::new(i)))
            .filter_map(|d| third(d.year(), d.month(), Weekday::Fri))
            .find(|&d| us_day(d, false) > t)
            .context(EMPTY)?;
        out.references = std::thread::scope(|scope| {
            let tasks: Vec<_> = roots
                .into_iter()
                .map(|root| {
                    scope.spawn(move || {
                        let meta = yahoo(root).ok()?;
                        if !matches!(meta["instrumentType"].as_str()?, "EQUITY" | "ETF") {
                            return None;
                        }
                        let spot = price(&meta["regularMarketPrice"]);
                        if !valid_price(spot) {
                            return None;
                        }
                        let step = if spot < D::from(50) {
                            D::ONE
                        } else {
                            D::from(5)
                        };
                        us_option(root, day, (spot / step).round() * step, p).ok()
                    })
                })
                .collect();
            tasks
                .into_iter()
                .filter_map(|j| j.join().ok().flatten())
                .collect()
        });
        ensure!(!out.references.is_empty(), EMPTY);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn split_markets_and_keep_indicative_rows_out_of_trades() {
        let t = 1798614711;
        let data = json!([
            {"f13":151,"f12":"ag2702P10000","f14":"沪银27年02月沽10000","f2":559.5,"f124":t,"f331":"ag2702"},
            {"f13":140,"f12":"m2705c3000","f14":"豆粕27年05月购3000","f2":30,"f124":t},
            {"f13":10,"f12":"10012909","f14":"500ETF沽1月6250","f2":0.148,"f124":t,"f331":"510500","f332":1,"f161":6.25,"f301":20270127},
            {"f13":12,"f12":"90007877","f14":"沪深300ETF购3月5433A","f2":0.0026,"f124":t,"f331":"159919","f332":0,"f161":5.433,"f301":20270324},
            {"f13":220,"f12":"IM2703","f14":"IM2703","f2":5781.8,"f124":t},
            {"f13":220,"f12":"IMm","f14":"IM主力合约","f2":5781.8,"f124":t},
            {"f13":220,"f12":"TL2703","f14":"TL2703","f2":120.33,"f124":t},
            {"f13":221,"f12":"MO2701-C-6000","f14":"中证1000购27年01月6000","f2":93,"f124":t},
            {"f13":221,"f12":"IO2701-P-3950","f14":"沪深300沽27年01月3950","f2":72.8,"f124":t}
        ]);
        let rows = data.as_array().unwrap();
        let read = |m, p| directory(m, p, rows, Some(D::from(7)), t);
        let goods = read(Market::Goods, Product::Put);
        assert!(goods.quotes.is_empty());
        assert_eq!(goods.references.len(), 1);
        assert_eq!(goods.references[0].symbol, "ag2702P10000");
        assert_eq!(
            read(Market::Goods, Product::Call).references[0].symbol,
            "m2705c3000"
        );
        let funds = read(Market::Funds, Product::Put);
        assert_eq!(funds.quotes[0].face, D::from(10000));
        assert_eq!(
            china::secid(&funds.quotes[0]).as_deref(),
            Some("10.10012909")
        );
        let adjusted = read(Market::Funds, Product::Call);
        assert!(adjusted.quotes.is_empty());
        assert_eq!(adjusted.references.len(), 1);
        assert_eq!(
            read(Market::Funds, Product::Future).references[0].name,
            "TL2703"
        );
        for (p, id, face) in [
            (Product::Future, "220.IM2703", 200),
            (Product::Call, "221.MO2701-C-6000", 100),
            (Product::Put, "221.IO2701-P-3950", 100),
        ] {
            let batch = read(Market::Index, p);
            assert_eq!(batch.quotes.len(), 1);
            assert!(batch.references.is_empty());
            let mut q = batch.quotes[0].clone();
            assert_eq!(china::secid(&q).as_deref(), Some(id));
            assert_eq!(q.face, D::from(face));
            q.current(t).unwrap();
            assert!(q.current(t + 4).is_err());
            assert!(super::super::valid_record(&q.key()));
            q.face += D::ONE;
            assert!(q.validate().is_err());
        }
        assert_eq!(
            directory(Market::Index, Product::Put, rows, None, t)
                .references
                .len(),
            1
        );
        assert!(
            directory(Market::Goods, Product::Put, rows, None, t + 8 * 86400)
                .references
                .is_empty()
        );
        for p in [Product::Call, Product::Put, Product::Future] {
            let sources = Market::All.sources(p);
            assert!(
                sources.contains(&Market::Us)
                    && sources.contains(&Market::Index)
                    && sources.contains(&Market::Goods)
                    && sources.contains(&Market::Funds)
                    && sources.contains(&Market::Taiwan)
                    && sources.contains(&Market::Crypto)
            );
            assert!(!sources.contains(&Market::Massive));
        }
    }
    #[test]
    #[ignore = "Public market data, no credentials"]
    fn public_directories() {
        let mut bad = Vec::new();
        for p in [Product::Future, Product::Call, Product::Put] {
            for m in [
                Market::Index,
                Market::Funds,
                Market::Goods,
                Market::Overseas,
                Market::Us,
            ] {
                if (m == Market::Overseas && p != Product::Future)
                    || (m == Market::Us && p == Product::Future)
                {
                    continue;
                }
                match fetch(m, p, "", 1, Default::default()) {
                    Ok(b) => {
                        println!(
                            "{p:?} {m:?} {} tradable / {} quotes / more {}",
                            b.quotes.len(),
                            b.references.len(),
                            b.more
                        );
                        if b.quotes.is_empty() && b.references.is_empty()
                            || (m == Market::Index || (m == Market::Funds && p != Product::Future))
                                && b.quotes.is_empty()
                        {
                            bad.push((m, p))
                        }
                    }
                    Err(e) => {
                        println!("{p:?} {m:?} {e}");
                        bad.push((m, p))
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(600));
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
