//! Mainland cash securities are a read-only feed. Symbol identity always includes the exchange.
use super::{client, list, s, Tick, ASHARE, D, V};
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::{BTreeMap, HashSet},
    io::Read,
    sync::OnceLock,
    time::Duration,
};

mod bars;
mod depth;
#[cfg(test)]
mod tests;
pub use bars::candles;
pub use depth::depth;

const INDEX: [(&str, &str); 7] = [
    ("sh000001", "上证指数"),
    ("sz399001", "深证成指"),
    ("sz399006", "创业板指"),
    ("sh000300", "沪深300"),
    ("sh000688", "科创50"),
    ("sh000016", "上证50"),
    ("sh000905", "中证500"),
];
const FIELDS: &str = "f2,f3,f6,f12,f13,f14";
const SINA_LIST: &str =
    "https://vip.stock.finance.sina.com.cn/quotes_service/api/json_v2.php/Market_Center";
const EM_LIST: &str = "https://push2.eastmoney.com/api/qt";
const MAX_PAGES: usize = 120;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub fn group(symbol: &str) -> Option<i32> {
    if symbol.len() != 8 || !symbol.is_ascii() || !symbol[2..].bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match (&symbol[..2], &symbol[2..]) {
        ("sh", n) if n.starts_with("000") => Some(1),
        ("sz", n) if n.starts_with("399") => Some(1),
        ("sh", n) if n.starts_with('6') => Some(2),
        ("sz", n) if n.starts_with(['0', '3']) => Some(3),
        ("bj", n) if n.starts_with(['4', '8']) || n.starts_with("92") => Some(4),
        _ => None,
    }
}
fn secid(symbol: &str) -> Result<String> {
    group(symbol).context("A 股代码无效")?;
    Ok(format!(
        "{}.{}",
        u8::from(symbol.starts_with("sh")),
        &symbol[2..]
    ))
}
fn download(url: &str, referer: &str) -> Result<Vec<u8>> {
    static HTTP: OnceLock<ureq::Agent> = OnceLock::new();
    let res = HTTP
        .get_or_init(client)
        .get(url)
        .timeout(Duration::from_secs(5))
        .set("User-Agent", UA)
        .set("Referer", referer)
        .call()
        .map_err(|_| anyhow::anyhow!("A 股行情源暂时不可用"))?;
    ensure!(res.status() == 200, "A 股行情请求失败");
    const MAX: u64 = 1024 * 1024;
    let mut buf = Vec::new();
    res.into_reader().take(MAX + 1).read_to_end(&mut buf)?;
    ensure!(
        !buf.is_empty() && buf.len() <= MAX as usize,
        "A 股行情响应大小异常"
    );
    Ok(buf)
}
fn eastmoney_get(url: &str) -> Result<V> {
    let v: V = serde_json::from_slice(&download(url, "https://quote.eastmoney.com/")?)?;
    ensure!(v["rc"] == 0 && !v["data"].is_null(), "东方财富暂无数据");
    Ok(v)
}
fn sina_get(url: &str) -> Result<Vec<u8>> {
    download(url, "https://finance.sina.com.cn/")
}
fn tencent_get(url: &str) -> Result<Vec<u8>> {
    download(url, "https://gu.qq.com/")
}

pub fn valid(t: &Tick) -> bool {
    t.source == ASHARE
        && t.key.starts_with("5:")
        && group(t.symbol()).is_some()
        && t.price > D::ZERO
        && t.change.is_finite()
        && t.change >= -100.0
        && t.volume.is_finite()
        && t.volume >= 0.0
        && t.units.is_none()
        && !t.label.is_empty()
        && t.label.len() <= 96
        && !t.label.chars().any(char::is_control)
}
fn tick(symbol: &str, name: &str, price: &str, change: f64, volume: &str) -> Option<Tick> {
    let t = Tick {
        source: ASHARE,
        key: format!("5:{symbol}"),
        label: name.trim().to_owned(),
        price: price.parse().ok()?,
        change,
        volume: volume.parse().ok()?,
        units: None,
    };
    valid(&t).then_some(t)
}
fn em_symbol(row: &V) -> Option<String> {
    let n = row["f12"].as_str()?;
    let prefix = match row["f13"].as_u64()? {
        1 => "sh",
        0 if n.starts_with(['4', '8']) || n.starts_with("92") => "bj",
        0 => "sz",
        _ => return None,
    };
    let id = format!("{prefix}{n}");
    group(&id).map(|_| id)
}
fn em_tick(row: &V) -> Option<Tick> {
    tick(
        &em_symbol(row)?,
        row["f14"].as_str()?,
        &s(&row["f2"]),
        s(&row["f3"]).parse().ok()?,
        &s(&row["f6"]),
    )
}
fn sina_tick(row: &V) -> Option<Tick> {
    tick(
        row["symbol"].as_str()?,
        row["name"].as_str()?,
        &s(&row["trade"]),
        s(&row["changepercent"]).parse().ok()?,
        &s(&row["amount"]),
    )
}

// CSV feeds use GBK. Read only ASCII identifiers and numbers. Names come from JSON or cache.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Feed {
    Sina,
    Tencent,
}
impl Feed {
    fn get(self, symbols: &[&str]) -> Result<String> {
        let ids = symbols.join(",");
        let bytes = match self {
            Self::Sina => sina_get(&format!("https://hq.sinajs.cn/list={ids}"))?,
            Self::Tencent => tencent_get(&format!("https://qt.gtimg.cn/q={ids}"))?,
        };
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
    fn fields<'a>(self, body: &'a str, id: &str) -> Option<Vec<&'a str>> {
        let (prefix, split) = if self == Self::Sina {
            ("var hq_str_", ',')
        } else {
            ("v_", '~')
        };
        let start = format!("{prefix}{id}=\"");
        let f: Vec<_> = body
            .lines()
            .find_map(|line| line.trim().strip_prefix(&start))?
            .split('"')
            .next()?
            .split(split)
            .collect();
        (f.len() > 32 && (self == Self::Sina || f[2] == &id[2..])).then_some(f)
    }
    fn quote(self, body: &str, id: &str) -> Option<Tick> {
        let f = self.fields(body, id)?;
        let (change, amount) = match self {
            Self::Sina => {
                let prev = f[2].parse::<f64>().ok()?;
                if prev <= 0. {
                    return None;
                }
                (
                    (f[3].parse::<f64>().ok()? / prev - 1.) * 100.,
                    f[9].to_owned(),
                )
            }
            Self::Tencent => {
                let amount = f
                    .get(35)?
                    .split('/')
                    .nth(2)
                    .filter(|n| !n.is_empty())
                    .map(str::to_string)
                    .or_else(|| Some((f.get(37)?.parse::<f64>().ok()? * 1e4).to_string()))?;
                (f[32].parse().ok()?, amount)
            }
        };
        let name = INDEX
            .iter()
            .find(|(code, _)| *code == id)
            .map_or(id, |(_, name)| *name);
        tick(id, name, f[3], change, &amount)
    }
}
fn em_quotes(ids: &[&str]) -> Result<Vec<Tick>> {
    let secids = ids
        .iter()
        .map(|id| secid(id))
        .collect::<Result<Vec<_>>>()?
        .join(",");
    let data = eastmoney_get(&format!(
        "{EM_LIST}/ulist.np/get?fltt=2&invt=2&secids={secids}&fields={FIELDS}"
    ))?;
    Ok(list(&data["data"]["diff"])?
        .iter()
        .filter_map(em_tick)
        .filter(|t| ids.contains(&t.symbol()))
        .collect())
}
fn with_fallback(
    ids: &[&str],
    primary: Result<Vec<Tick>>,
    mut request: impl FnMut(Feed, &[&str]) -> Result<String>,
) -> Result<Vec<Tick>> {
    let mut ticks = primary.unwrap_or_default();
    for feed in [Feed::Tencent, Feed::Sina] {
        let missing: Vec<_> = ids
            .iter()
            .copied()
            .filter(|id| !ticks.iter().any(|t| t.symbol() == *id))
            .collect();
        if missing.is_empty() {
            break;
        }
        if let Ok(body) = request(feed, &missing) {
            ticks.extend(missing.iter().filter_map(|id| feed.quote(&body, id)));
        }
    }
    ensure!(!ticks.is_empty(), "A 股报价源暂时不可用");
    Ok(ticks)
}
pub(crate) fn priority(selected: &str, stars: &[String]) -> Result<Vec<Tick>> {
    priority_with_holdings(selected, &[], stars)
}
pub(crate) fn priority_with_holdings(
    selected: &str,
    holdings: &[String],
    stars: &[String],
) -> Result<Vec<Tick>> {
    let mut ids: Vec<_> = INDEX.iter().map(|x| x.0).collect();
    for key in std::iter::once(selected)
        .chain(holdings.iter().map(String::as_str))
        .chain(stars.iter().map(String::as_str))
    {
        if let Some(id) = key.strip_prefix("5:").filter(|id| group(id).is_some()) {
            if !ids.contains(&id) {
                ids.push(id);
            }
            if ids.len() >= 60.max(holdings.len() + INDEX.len() + 1) {
                break;
            }
        }
    }
    let mut result = vec![];
    for chunk in ids.chunks(60) {
        if let Ok(ticks) = with_fallback(chunk, em_quotes(chunk), |feed, ids| feed.get(ids)) {
            result.extend(ticks);
        }
    }
    ensure!(!result.is_empty(), "A 股报价源暂时不可用");
    Ok(result)
}

#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct Cursor {
    page: usize, // zero based
    sina: bool,
}
pub(crate) struct Batch {
    pub ticks: Vec<Tick>,
    pub next: Cursor,
    pub restarted: bool,
    pub complete: bool,
}
fn check_page(page: usize, size: usize, total: usize) -> Result<bool> {
    let offset = page * 100;
    ensure!(
        (1..=MAX_PAGES * 100).contains(&total)
            && offset <= total
            && size == (total - offset).min(100),
        "A 股分页不完整"
    );
    Ok(offset + size == total)
}
fn page(cursor: Cursor) -> Result<(Vec<Tick>, bool)> {
    ensure!(cursor.page < MAX_PAGES, "A 股分页超过上限");
    let pn = cursor.page + 1;
    let (rows, last) = if cursor.sina {
        let url = format!(
            "{SINA_LIST}.getHQNodeData?page={pn}&num=100&sort=symbol&asc=1\
             &node=hs_a&symbol=&_s_r_a=page"
        );
        let json: V = serde_json::from_slice(&sina_get(&url)?)?;
        let raw = list(&json)?;
        ensure!(raw.len() <= 100, "新浪分页无效");
        // A throttled server may reply 200 with [] mid-pass. Confirm the last
        // offset independently before pruning any records from the cache.
        if raw.len() < 100 {
            let count_url = format!("{SINA_LIST}.getHQNodeStockCount?node=hs_a");
            let count: V = serde_json::from_slice(&sina_get(&count_url)?)?;
            check_page(cursor.page, raw.len(), s(&count).parse()?)?;
            if raw.is_empty() {
                return Ok((vec![], true));
            }
        }
        (
            raw.iter().filter_map(sina_tick).collect::<Vec<_>>(),
            raw.len() < 100,
        )
    } else {
        let url = format!(
            "{EM_LIST}/clist/get?pn={pn}&pz=100&po=0&np=1&fltt=2&invt=2&fid=f12\
             &fs=m:0+t:6,m:0+t:80,m:1+t:2,m:1+t:23,m:0+t:81+s:2048&fields={FIELDS}"
        );
        let v = eastmoney_get(&url)?;
        let total = v["data"]["total"].as_u64().context("缺少分页总数")? as usize;
        let raw = list(&v["data"]["diff"])?;
        let last = check_page(cursor.page, raw.len(), total)?;
        (raw.iter().filter_map(em_tick).collect(), last)
    };
    ensure!(!rows.is_empty(), "A 股分页无有效报价");
    Ok((rows, last))
}
// Never mix offsets between vendors. Keep the previous snapshot until a complete pass succeeds.
pub(crate) fn batch(cursor: Cursor) -> Result<Batch> {
    read_batch(cursor, page, || {
        std::thread::sleep(Duration::from_millis(420))
    })
}
fn read_batch(
    mut cursor: Cursor,
    mut fetch: impl FnMut(Cursor) -> Result<(Vec<Tick>, bool)>,
    pace: impl Fn(),
) -> Result<Batch> {
    let mut ticks = Vec::new();
    let mut restarted = false;
    for i in 0..3 {
        if i > 0 {
            pace();
        }
        let (rows, last) = match fetch(cursor) {
            Ok(v) => v,
            Err(_) if !cursor.sina => {
                cursor = Cursor {
                    page: 0,
                    sina: true,
                };
                restarted = true;
                ticks.clear();
                fetch(cursor)?
            }
            Err(err) => return Err(err),
        };
        ticks.extend(rows);
        if last {
            return Ok(Batch {
                ticks,
                next: Cursor::default(),
                restarted,
                complete: true,
            });
        }
        cursor.page += 1;
    }
    Ok(Batch {
        ticks,
        next: cursor,
        restarted,
        complete: false,
    })
}
pub(crate) fn merge(values: &mut Vec<Tick>, incoming: Vec<Tick>) {
    // Only allocate keys for the new batch, including during the 12 s fast refresh.
    let mut map: BTreeMap<_, _> = incoming.into_iter().map(|t| (t.key.clone(), t)).collect();
    for old in values.iter_mut() {
        if map.is_empty() {
            return;
        }
        if let Some(mut new) = map.remove(&old.key) {
            if new.label == new.symbol() {
                new.label.clone_from(&old.label);
            }
            *old = new;
        }
    }
    let new_indices = map.values().any(|t| group(t.symbol()) == Some(1));
    values.extend(map.into_values());
    if new_indices {
        values.sort_by_key(|t| group(t.symbol()) != Some(1));
    }
}
pub(crate) fn retain_round(values: &mut Vec<Tick>, seen: &mut HashSet<String>) {
    values.retain(|t| group(t.symbol()) == Some(1) || seen.contains(&t.key));
    seen.clear();
}
// Blocking API for non-UI callers. Desk consumes the same pages incrementally.
pub fn quotes() -> Result<Vec<Tick>> {
    let mut result = priority("", &[]).unwrap_or_default();
    let mut cursor = Cursor::default();
    let mut stocks = vec![];
    loop {
        let b = batch(cursor)?;
        if b.restarted {
            stocks.clear()
        }
        stocks.extend(b.ticks);
        cursor = b.next;
        if b.complete {
            break;
        }
        std::thread::sleep(Duration::from_millis(900));
    }
    if stocks.is_empty() {
        bail!("A 股暂无有效股票报价")
    }
    merge(&mut result, stocks);
    Ok(result)
}
