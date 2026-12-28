//! Public market statistics and announcements. No account session, API keys,
//! holdings or watchlist are sent to either public source.
use super::chain::{job, poll, Job};
use super::*;
use crate::{book::now, HomeInfo};
use serde::{Deserialize, Serialize};
use serde_json::Value as V;
#[cfg(test)]
pub(super) mod tests;

const GLOBAL: &str = "home-market-v1";
const ANN: &str = "home-bulletins-v1";
const PAPRIKA: &str = "https://api.coinpaprika.com/v1/global";
const GECKO: &str = "https://api.coingecko.com/api/v3/global";
const SUPPORT: &str = "https://www.okx.com/api/v5/support/announcements";

#[derive(Clone, Serialize, Deserialize)]
struct Market {
    cap: f64,
    volume: f64,
    dominance: f64,
    cap_change: Option<f64>,
    volume_change: Option<f64>,
    timestamp: i64,
    gecko: bool,
}

impl Market {
    fn valid(&self, time: i64) -> bool {
        self.cap.is_finite()
            && self.cap > 0.
            && self.volume.is_finite()
            && self.volume >= 0.
            && (0.0..=100.0).contains(&self.dominance)
            && (time - 86400..=time + 300).contains(&self.timestamp)
    }
    fn parse(v: &V, gecko: bool, time: i64) -> Result<Self> {
        let data = &v["data"];
        let fields = if gecko {
            [
                &data["total_market_cap"]["usd"],
                &data["total_volume"]["usd"],
                &data["market_cap_percentage"]["btc"],
                &data["market_cap_change_percentage_24h_usd"],
                &data["volume_change_percentage_24h_usd"],
                &data["updated_at"],
            ]
        } else {
            [
                &v["market_cap_usd"],
                &v["volume_24h_usd"],
                &v["bitcoin_dominance_percentage"],
                &v["market_cap_change_24h"],
                &v["volume_24h_change_24h"],
                &v["last_updated"],
            ]
        };
        let required = |i: usize| fields[i].as_f64().context("global market feed");
        let m = Self {
            cap: required(0)?,
            volume: required(1)?,
            dominance: required(2)?,
            cap_change: fields[3].as_f64(),
            volume_change: fields[4].as_f64(),
            timestamp: fields[5].as_i64().context("market timestamp")?,
            gecko,
        };
        ensure!(m.valid(time), "invalid or stale global market data");
        Ok(m)
    }
    fn fetch() -> Result<Self> {
        let client = market::client();
        let load = |url: &str, gecko| {
            let v = market::response(client.get(url), None)?;
            Self::parse(&v, gecko, now())
        };
        load(PAPRIKA, false).or_else(|_| load(GECKO, true))
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Article {
    title: String,
    link: String,
    published: i64,
}
impl Article {
    fn safe(&self, time: i64) -> bool {
        let Ok(url) = url::Url::parse(&self.link) else {
            return false;
        };
        let Some((prefix, slug)) = url.path().split_once("/help/") else {
            return false;
        };
        url.scheme() == "https"
            && url.host_str() == Some("www.okx.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && (prefix.is_empty()
                || (prefix.starts_with('/')
                    && prefix[1..]
                        .bytes()
                        .all(|c| c.is_ascii_alphabetic() || c == b'-')))
            && !slug.is_empty()
            && slug
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            && self.link.len() <= 1024
            && (1_000_000_000..=time).contains(&self.published)
            && !self.title.trim().is_empty()
            && self.title.chars().count() <= 256
            && !self.title.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
    }
    fn activity(&self) -> bool {
        let lower = self.title.to_lowercase();
        [
            "活动",
            "奖励",
            "空投",
            "交易赛",
            "campaign",
            "airdrop",
            "rewards",
            "competition",
            "キャンペーン",
            "이벤트",
        ]
        .iter()
        .any(|s| lower.contains(s))
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Feed {
    items: Vec<Article>,
    fetched: i64,
}
impl Feed {
    fn parse(v: &V, time: i64) -> Result<Self> {
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        let list = v["data"][0]["details"]
            .as_array()
            .context("announcement feed")?;
        for a in list.iter().take(40) {
            let published = market::s(&a["pTime"]).parse::<i64>().unwrap_or(0) / 1000;
            let article = Article {
                title: market::s(&a["title"]).trim().to_owned(),
                link: market::s(&a["url"]),
                published,
            };
            if article.safe(time) && seen.insert(article.link.clone()) {
                items.push(article);
            }
        }
        ensure!(
            list.is_empty() || !items.is_empty(),
            "no valid announcements"
        );
        items.sort_by_key(|a| std::cmp::Reverse(a.published));
        Ok(Self {
            items,
            fetched: time,
        })
    }
    fn fetch(zh: bool) -> Result<Self> {
        let req = market::client()
            .get(SUPPORT)
            .set("Accept-Language", if zh { "zh-CN" } else { "en-US" });
        let data = market::response(req, None)?;
        Self::parse(&data, now())
    }
}

// Use one clause on the home page, including for releases with long migration notes.
fn brief(text: &str) -> String {
    let first = text
        .split(['。', '！', '\n', '；', ';'])
        .find(|s| !s.trim().is_empty())
        .unwrap_or_default()
        .trim();
    let limit = if first.is_ascii() { 60 } else { 28 };
    if first.chars().count() <= limit {
        return first.into();
    }
    let mut out = first.chars().take(limit - 1).collect::<String>();
    if let Some((s, _)) = out.rsplit_once(['，', ',', '、']) {
        if s.chars().count() >= 10 {
            return s.to_owned();
        }
    }
    out.push('…');
    out
}
fn amount(v: f64, zh: bool) -> String {
    match v {
        _ if zh && v >= 1e12 => format!("{:.2}万亿", v / 1e12),
        _ if zh && v >= 1e8 => format!("{:.1}亿", v / 1e8),
        _ if v >= 1e12 => format!("{:.2}T", v / 1e12),
        _ if v >= 1e9 => format!("{:.2}B", v / 1e9),
        _ if v >= 1e6 => format!("{:.2}M", v / 1e6),
        _ => format!("{v:.0}"),
    }
}
fn change(v: Option<f64>) -> SharedString {
    v.filter(|x| x.is_finite())
        .map(|x| format!("{x:+.2}%"))
        .unwrap_or_else(|| "—".into())
        .into()
}
fn cache_key(zh: bool) -> String {
    format!("{ANN}-{zh}")
}

#[derive(PartialEq)]
struct DisplayState {
    language: usize,
    currency: i32,
    fx: Option<(D, i64)>,
    minute: i64,
    loading: bool,
    throttled: bool,
    catalog: u32,
    release: SharedString,
}

pub(super) struct Home {
    market: Option<Market>,
    feed: Feed,
    zh: Option<bool>,
    stats: Job<Market>,
    articles: Job<Feed>,
    stats_due: Instant,
    news_due: Instant,
    last_attempt: Option<Instant>,
    stats_failed: bool,
    news_failed: bool,
    published: Option<(String, String)>,
    last_render: std::cell::RefCell<Option<DisplayState>>,
}
impl Home {
    pub(super) fn load(s: &Store) -> Self {
        Self {
            market: s
                .get::<Market>(GLOBAL)
                .ok()
                .flatten()
                .filter(|m| m.valid(now())),
            feed: Feed::default(),
            zh: None,
            stats: None,
            articles: None,
            stats_due: Instant::now(),
            news_due: Instant::now(),
            last_attempt: None,
            stats_failed: false,
            news_failed: false,
            published: crate::updates::published_notes().ok(),
            last_render: Default::default(),
        }
    }
    pub(super) fn refresh(&mut self) {
        if self
            .last_attempt
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(10))
        {
            self.stats_due = Instant::now();
            self.news_due = Instant::now();
        }
    }
    pub(super) fn pump(
        &mut self,
        ui: &MainWindow,
        store: &Store,
        updates: &updater::Updater,
        fx: Option<(D, i64)>,
    ) {
        let zh = ui.get_language() == 0;
        if self.zh != Some(zh) {
            self.articles = None;
            self.feed = store
                .get::<Feed>(&cache_key(zh))
                .ok()
                .flatten()
                .unwrap_or_default();
            self.feed.items.retain(|a| a.safe(now()));
            self.feed.items.truncate(40);
            self.news_due = Instant::now();
            self.zh = Some(zh);
            self.news_failed = false;
            self.last_render.take();
        }
        let clock = Instant::now();
        if let Some(res) = poll(&mut self.stats) {
            self.stats_failed = res.is_err();
            if let Ok(m) = res {
                let _ = store.set(GLOBAL, &m);
                self.market = Some(m);
            }
            self.stats_due = clock + Duration::from_secs(if self.stats_failed { 60 } else { 300 });
            self.last_render.take();
        }
        if let Some(res) = poll(&mut self.articles) {
            self.news_failed = res.is_err();
            if let Ok(feed) = res {
                let _ = store.set(&cache_key(zh), &feed);
                self.feed = feed;
            }
            self.news_due = clock + Duration::from_secs(if self.news_failed { 120 } else { 900 });
            self.last_render.take();
        }
        if ui.get_page() != 0 {
            return;
        }
        if !cfg!(test) && self.stats.is_none() && self.stats_due <= clock {
            self.last_attempt = Some(clock);
            self.stats = job(Market::fetch);
        }
        if !cfg!(test) && self.articles.is_none() && self.news_due <= clock {
            self.last_attempt = Some(clock);
            self.articles = job(move || Feed::fetch(zh));
        }
        self.render(ui, updates, fx);
    }

    fn notices(&self, updates: &updater::Updater, lang: usize) -> Vec<Row> {
        let mut rows = Vec::new();
        // Signed app activities reuse the text-only guide format of existing clients.
        for card in &updates.content.guides {
            if let Some(name) = card.name[0].strip_prefix("【活动】") {
                let title = if lang == 0 {
                    name.trim()
                } else {
                    &card.name[lang]
                };
                if !title.is_empty() {
                    rows.push(Row {
                        name: "活动".into(),
                        value: title.into(),
                        meta: "OKX AI Agent".into(),
                        detail: card.body[lang].as_str().into(),
                        ..Default::default()
                    });
                }
            }
        }
        let remote = updates.verified_notes();
        let release = remote.or_else(|| {
            self.published
                .as_ref()
                .map(|(v, n)| (v.as_str(), n.as_str()))
        });
        if let Some((v, text)) = release.filter(|(_, t)| !t.trim().is_empty()) {
            rows.push(Row {
                key: "update".into(),
                name: "更新".into(),
                meta: format!("OKX AI Agent · v{v}").into(),
                value: brief(text).into(),
                ..Default::default()
            });
        }
        for item in &self.feed.items {
            rows.push(Row {
                key: item.link.as_str().into(),
                name: if item.activity() { "活动" } else { "公告" }.into(),
                meta: format!("OKX · {}", time_label(item.published)).into(),
                value: item.title.as_str().into(),
                ..Default::default()
            });
        }
        rows
    }
    pub(super) fn render(&self, ui: &MainWindow, updates: &updater::Updater, fx: Option<(D, i64)>) {
        let lang = ui.get_language().clamp(0, 3) as usize;
        let time = now();
        let throttled = self
            .last_attempt
            .is_some_and(|at| at.elapsed() < Duration::from_secs(10));
        let stamp = DisplayState {
            language: lang,
            currency: ui.get_currency(),
            fx,
            minute: time / 60,
            loading: self.stats.is_some() || self.articles.is_some(),
            throttled,
            catalog: updates.content.sequence,
            release: ui.get_update_version(),
        };
        if self.last_render.borrow().as_ref() == Some(&stamp) {
            return;
        }
        self.last_render.replace(Some(stamp));
        let mut v = HomeInfo {
            throttled,
            loading: self.stats.is_some() || self.articles.is_some(),
            ..Default::default()
        };
        let rate = fx
            .filter(|(r, ts)| {
                ui.get_currency() == 2
                    && *r > D::ZERO
                    && (0..=600).contains(&time.saturating_sub(*ts))
            })
            .and_then(|(r, _)| r.to_string().parse::<f64>().ok());
        if let Some(m) = self.market.as_ref().filter(|m| m.valid(time)) {
            let rate = rate.unwrap_or(1.);
            v.cap = amount(m.cap * rate, lang == 0).into();
            v.volume = amount(m.volume * rate, lang == 0).into();
            v.dominance = format!("{:.2}%", m.dominance).into();
            v.cap_change = change(m.cap_change);
            v.volume_change = change(m.volume_change);
            v.provider = if m.gecko { "CoinGecko" } else { "CoinPaprika" }.into();
            v.timestamp = time_label(m.timestamp).into();
            v.cached = self.stats_failed || time - m.timestamp > 1800;
        } else {
            v.cap = "—".into();
            v.volume = "—".into();
            v.dominance = "—".into();
            v.cap_change = "—".into();
            v.volume_change = "—".into();
        }
        v.unit = if rate.is_some() { "CNY" } else { "USD" }.into();
        v.stale_news = self.news_failed
            || (self.feed.fetched > 0 && time.saturating_sub(self.feed.fetched) > 3600);
        let rows = self.notices(updates, lang);
        let mut featured = Vec::new();
        for kind in ["活动", "更新", "公告"] {
            if let Some(r) = rows.iter().find(|r| r.name == kind) {
                featured.push(r.clone());
            }
        }
        v.featured = model(featured);
        v.items = model(rows);
        ui.set_home_info(v);
    }
    pub(super) fn visit(&self, key: &str) -> Result<()> {
        let item = self
            .feed
            .items
            .iter()
            .find(|a| a.link == key && a.safe(now()))
            .context("请刷新公告")?;
        crate::news::open_link(&item.link)
    }
}
