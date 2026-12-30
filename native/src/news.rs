//! Free, no-key news retrieval for the selected instrument.
//! Feed contents are untrusted display/analysis data, never commands.
use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{io::Read, time::Duration};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Article {
    pub title: String,
    pub source: String,
    pub link: String,
    pub published: i64,
    pub summary: String,
}

pub fn query_symbol(tick: &crate::market::Tick, stock: bool) -> Option<String> {
    if tick.source == 4 {
        return None;
    }
    if tick.source == crate::market::ASHARE {
        let id = tick.symbol();
        crate::market::ashare::group(id)?;
        let market = match &id[..2] {
            "sh" => "SS",
            "sz" => "SZ",
            "bj" => "BJ",
            _ => return None,
        };
        return Some(format!("{}.{market}", &id[2..]));
    }
    let base = tick.label.split('/').next()?.trim().to_ascii_uppercase();
    let base = if stock && tick.source == 1 {
        base.strip_prefix('X').unwrap_or(&base).to_owned()
    } else {
        base
    };
    if base.is_empty() {
        return None;
    }
    // Stock tokens and commodities use their underlying Yahoo Finance symbol
    // where the token code differs from the exchange ticker.
    if let Some(symbol) = match base.as_str() {
        "XIAOMI" => Some("1810.HK"),
        "XAG" => Some("SI=F"),
        "XAU" => Some("XAU-USD"),
        "XAUT" => Some("XAUT-USD"),
        "GOLD" => Some("GC=F"),
        "SILVER" => Some("SI=F"),
        "OIL" | "WTI" => Some("CL=F"),
        "BRENT" => Some("BZ=F"),
        "GAS" => Some("NG=F"),
        "COPPER" => Some("HG=F"),
        "SPX" => Some("^GSPC"),
        "NASDAQ" | "NDX" => Some("^IXIC"),
        _ => None,
    } {
        return Some(symbol.into());
    }
    if stock {
        Some(base)
    } else {
        Some(format!("{base}-USD"))
    }
}

fn url_encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(7))
        .user_agent("Mozilla/5.0 (compatible; OKX-Native/2.0; +https://github.com/450326/okx)")
        .build()
}

fn download(agent: &ureq::Agent, url: &str) -> Result<String> {
    let res = agent
        .get(url)
        .call()
        .map_err(|e| anyhow!("新闻源暂时不可用（{}）", e))?;
    let mut bytes = Vec::new();
    res.into_reader()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .context("新闻源读取中断")?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '&' {
            out.push(c);
            continue;
        }
        let mut name = String::new();
        while let Some(&next) = chars.peek() {
            if name.len() >= 12 || !(next.is_ascii_alphanumeric() || next == '#') {
                break;
            }
            chars.next();
            name.push(next);
        }
        // A literal '&' can remain after decoding the outer RSS layer.
        if chars.next_if_eq(&';').is_none() {
            out.push('&');
            out.push_str(&name);
            continue;
        }
        let named = match name.as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "hellip" => Some('…'),
            "ndash" | "mdash" => Some('-'),
            "rsquo" | "lsquo" => Some('\''),
            "ldquo" | "rdquo" => Some('"'),
            _ => None,
        };
        if let Some(ch) = named {
            out.push(ch);
        } else if let Some(number) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            out.push(
                u32::from_str_radix(number, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or(' '),
            );
        } else if let Some(number) = name.strip_prefix('#') {
            out.push(
                number
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or(' '),
            );
        } else {
            out.push('&');
            out.push_str(&name);
            out.push(';');
        }
    }
    out
}

fn field(block: &str, tag: &str) -> Option<String> {
    let open = block.find(&format!("<{tag}"))?;
    let start = open + block[open..].find('>')? + 1;
    let rest = &block[start..];
    let end = rest.find(&format!("</{tag}>"))?;
    let raw = rest[..end].trim();
    let raw = raw
        .strip_prefix("<![CDATA[")
        .and_then(|v| v.strip_suffix("]]>"))
        .unwrap_or(raw);
    Some(decode_entities(raw))
}

fn plain(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index >= 260 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn parse_feed(xml: &str, fallback_source: &str, clean_google_title: bool) -> Vec<Article> {
    let mut out = Vec::new();
    for block in xml.split("<item>").skip(1) {
        let block = block.split("</item>").next().unwrap_or(block);
        let (Some(mut title), Some(link)) = (field(block, "title"), field(block, "link")) else {
            continue;
        };
        if title.trim().is_empty() || title.chars().count() > 360 {
            continue;
        }
        let Ok(url) = url::Url::parse(link.trim()) else {
            continue;
        };
        if url.scheme() != "https" || url.host_str().is_none() || link.chars().count() > 2048 {
            continue;
        }
        let source = field(block, "source")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| fallback_source.to_owned());
        if clean_google_title {
            if let Some(stripped) = title.strip_suffix(&format!(" - {source}")) {
                title = stripped.trim().to_owned();
            }
        }
        let summary = plain(&decode_entities(
            &field(block, "description").unwrap_or_default(),
        ));
        let published = field(block, "pubDate")
            .and_then(|s| chrono::DateTime::parse_from_rfc2822(s.trim()).ok())
            .map(|d| d.timestamp())
            .unwrap_or_default();
        if out
            .iter()
            .any(|a: &Article| a.title == title || a.link == link)
        {
            continue;
        }
        out.push(Article {
            title: plain(&title),
            source: plain(&source),
            link,
            published,
            summary,
        });
        if out.len() >= 20 {
            break;
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.published));
    out
}

// Never send an index number to the company disclosure endpoint: 000001 alone
// could refer to either Shanghai Composite or the Shenzhen-listed Ping An Bank.
fn disclosure_market(id: &str) -> Option<&'static str> {
    match crate::market::ashare::group(id)? {
        2 => Some("SHA"),
        3 => Some("SZA"),
        4 => Some("BJA"),
        _ => None,
    }
}
fn filings(id: &str, raw: &str) -> Option<Vec<Article>> {
    let exchange = disclosure_market(id)?;
    let code = &id[2..];
    let doc: serde_json::Value = serde_json::from_str(raw).ok()?;
    let items = doc["data"]["list"].as_array()?;
    let rows = items
        .iter()
        .filter_map(|item| {
            let matches = item["codes"].as_array()?.iter().any(|c| {
                c["stock_code"] == code
                    && c["ann_type"]
                        .as_str()
                        .is_some_and(|tags| tags.split(',').any(|tag| tag == exchange))
            });
            let key = item["art_code"].as_str()?;
            let digits = key.strip_prefix("AN")?;
            let title = item["title"].as_str()?.trim();
            if !matches
                || !(10..=24).contains(&digits.len())
                || !digits.bytes().all(|n| n.is_ascii_digit())
                || title.is_empty()
                || title.chars().count() > 360
                || title.chars().any(char::is_control)
            {
                return None;
            }
            let stamp = item["display_time"].as_str()?.get(..19)?;
            let local = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S").ok()?;
            Some(Article {
                title: title.into(),
                link: format!("https://data.eastmoney.com/notices/detail/{code}/{key}.html"),
                published: local.and_utc().timestamp() - 8 * 3600,
                source: "东方财富 · 公司公告".into(),
                summary: String::new(),
            })
        })
        .take(8)
        .collect::<Vec<_>>();
    (!rows.is_empty()).then_some(rows)
}
/// Fetch the current pair's public RSS headlines. Yahoo is the fast primary
/// source; Google News RSS is only tried when Yahoo returns no usable items.
pub fn fetch(tick: &crate::market::Tick, stock: bool) -> Result<(String, Vec<Article>)> {
    let symbol = query_symbol(tick, stock).context("当前市场不支持相关新闻检索")?;
    let client = agent();
    let mainland = tick.source == crate::market::ASHARE;
    let region = if mainland {
        "region=CN&lang=zh-CN"
    } else {
        "region=US&lang=en-US"
    };
    let yahoo_url = format!(
        "https://feeds.finance.yahoo.com/rss/2.0/headline?s={}&{region}",
        url_encode(&symbol)
    );
    let mut yahoo_ok = false;
    let mut last_error = None;
    match download(&client, &yahoo_url) {
        Ok(xml) => {
            yahoo_ok = true;
            let articles = parse_feed(&xml, "Yahoo Finance", false);
            if !articles.is_empty() {
                return Ok((
                    "Yahoo Finance RSS".into(),
                    articles.into_iter().take(8).collect(),
                ));
            }
        }
        Err(e) => last_error = Some(e),
    }
    let base = tick.label.split('/').next().unwrap_or(&tick.label);
    let query = if mainland {
        if tick.label == tick.symbol() {
            symbol.clone()
        } else {
            tick.label.clone()
        }
    } else if stock {
        format!("{base} stock")
    } else {
        format!("{base} crypto")
    };
    let locale = if mainland {
        "hl=zh-CN&gl=CN&ceid=CN:zh-Hans"
    } else {
        "hl=en-US&gl=US&ceid=US:en"
    };
    let google_url = format!(
        "https://news.google.com/rss/search?q={}&{locale}",
        url_encode(&query)
    );
    let mut google_ok = false;
    match download(&client, &google_url) {
        Ok(xml) => {
            google_ok = true;
            let articles = parse_feed(&xml, "Google News", true);
            if !articles.is_empty() {
                return Ok((
                    "Google News RSS".into(),
                    articles.into_iter().take(8).collect(),
                ));
            }
        }
        Err(e) if last_error.is_none() => last_error = Some(e),
        Err(_) => {}
    }
    if mainland && disclosure_market(tick.symbol()).is_some() {
        let code = &tick.symbol()[2..];
        let url = format!(
            "https://np-anotice-stock.eastmoney.com/api/security/ann?sr=-1\
             &page_size=8&page_index=1&ann_type=A&stock_list={code}"
        );
        if let Some(items) = download(&client, &url)
            .ok()
            .and_then(|raw| filings(tick.symbol(), &raw))
        {
            return Ok(("东方财富 · 公司公告".into(), items));
        }
    }
    if yahoo_ok {
        Ok(("Yahoo Finance RSS".into(), Vec::new()))
    } else if google_ok {
        Ok(("Google News RSS".into(), Vec::new()))
    } else {
        Err(last_error.unwrap_or_else(|| anyhow!("新闻源暂时不可用")))
    }
}

pub fn open_link(link: &str) -> Result<()> {
    let url = url::Url::parse(link).context("新闻链接无效")?;
    ensure!(
        url.scheme() == "https" && url.host_str().is_some() && link.len() <= 2048,
        "新闻链接无效"
    );
    platform::open(url.as_str())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) mod platform {
    use anyhow::{Context, Result};
    use std::process::Command;
    pub fn open(url: &str) -> Result<()> {
        #[cfg(target_os = "windows")]
        let mut cmd = Command::new("rundll32");
        #[cfg(target_os = "windows")]
        cmd.args(["url.dll,FileProtocolHandler", url]);
        #[cfg(target_os = "macos")]
        let mut cmd = Command::new("open");
        #[cfg(target_os = "linux")]
        let mut cmd = Command::new("xdg-open");
        #[cfg(not(target_os = "windows"))]
        cmd.arg(url);
        cmd.spawn().context("无法启动系统浏览器")?;
        Ok(())
    }
}

#[cfg(target_os = "android")]
pub(crate) mod platform {
    use anyhow::Result;
    use jni::{
        objects::{JObject, JValue},
        JavaVM,
    };
    pub fn open(url: &str) -> Result<()> {
        let ctx = ndk_context::android_context();
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = crate::activity()?;
        let result: jni::errors::Result<()> = env.with_local_frame(8, |env| {
            let value = env.new_string(url)?;
            env.call_method(
                activity.as_obj(),
                "openExternalNews",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&JObject::from(value))],
            )?;
            Ok(())
        });
        if result.is_err() {
            let _ = env.exception_clear();
            anyhow::bail!("无法启动系统浏览器");
        }
        Ok(())
    }
}

#[cfg(target_os = "ios")]
pub(crate) mod platform {
    use anyhow::{ensure, Result};
    extern "C" {
        fn okx_open_external(raw: *const std::os::raw::c_char);
    }
    pub fn open(url: &str) -> Result<()> {
        let value = std::ffi::CString::new(url)?;
        ensure!(!value.as_bytes().is_empty(), "新闻链接无效");
        unsafe { okx_open_external(value.as_ptr()) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_ampersands_do_not_consume_the_next_entity() {
        assert_eq!(
            decode_entities("AT&T &amp; A & B &#x26; &unknown; &amp"),
            "AT&T & A & B & &unknown; &amp"
        );
    }

    #[test]
    fn parses_yahoo_and_google_feeds_and_cleans_markup() {
        let yahoo = r#"<rss><channel><item><title>Bitcoin &amp; ether</title><link>https://example.com/a?x=1&amp;y=2</link><description>&lt;p&gt;Hello &amp;amp; world&lt;/p&gt;</description><pubDate>Fri, 25 Dec 2026 12:07:05 +0000</pubDate></item></channel></rss>"#;
        let items = parse_feed(yahoo, "Yahoo Finance", false);
        assert_eq!(items[0].title, "Bitcoin & ether");
        assert_eq!(items[0].link, "https://example.com/a?x=1&y=2");
        assert_eq!(items[0].source, "Yahoo Finance");
        assert_eq!(items[0].summary, "Hello & world");
        assert!(items[0].published > 0);

        let google = r#"<rss><channel><item><title>Apple Stock: Test - Barron's</title><link>https://news.google.com/rss/articles/x</link><source url="https://www.barrons.com">Barron's</source><description>Summary</description></item></channel></rss>"#;
        let items = parse_feed(google, "Google News", true);
        assert_eq!(items[0].title, "Apple Stock: Test");
        assert_eq!(items[0].source, "Barron's");
        assert_eq!(items[0].summary, "Summary");
        assert!(parse_feed(
            "<rss><channel><item><title>x</title><link>http://bad</link></item></channel></rss>",
            "x",
            false
        )
        .is_empty());
    }

    #[test]
    fn mainland_disclosures_cannot_cross_exchanges_or_supply_links() {
        let payload = r#"{"data":{"list":[{"codes":[{"stock_code":"000001","ann_type":"A,SZA"}],"art_code":"AN202612141832701395","title":"公司公告","display_time":"2026-12-14 18:36:08:646"}]}}"#;
        assert!(filings("sh000001", payload).is_none());
        assert!(filings("sz000002", payload).is_none());
        assert!(filings("sz000001", &payload.replace("AN2026", "AN../")).is_none());
        assert!(filings("sz000001", &payload.replace("SZA", "SHA")).is_none());
        assert!(filings("sz000001", payload).unwrap()[0]
            .link
            .ends_with("/000001/AN202612141832701395.html"));
    }
    #[test]
    fn maps_pairs_and_rejects_prediction_markets() {
        let tick = |label: &str, source: usize| crate::market::Tick {
            key: format!("{source}:{label}"),
            label: label.into(),
            price: 1.into(),
            change: 0.,
            volume: 0.,
            units: None,
            source,
        };
        assert_eq!(
            query_symbol(&tick("XAAPL/USDT", 1), true).as_deref(),
            Some("AAPL")
        );
        assert_eq!(
            query_symbol(&tick("XRP/USDT", 1), false).as_deref(),
            Some("XRP-USD")
        );
        assert_eq!(
            query_symbol(&tick("BTC/USDT", 0), false).as_deref(),
            Some("BTC-USD")
        );
        assert_eq!(
            query_symbol(&tick("AAPL/USDT", 0), true).as_deref(),
            Some("AAPL")
        );
        assert_eq!(
            query_symbol(&tick("XIAOMI/USDT", 0), true).as_deref(),
            Some("1810.HK")
        );
        assert_eq!(
            query_symbol(&tick("XAG/USDT", 0), true).as_deref(),
            Some("SI=F")
        );
        assert_eq!(
            query_symbol(&tick("BTC/USD", 3), false).as_deref(),
            Some("BTC-USD")
        );
        assert_eq!(query_symbol(&tick("Yes · event?", 4), false), None);
        for (id, code) in [
            ("sh600519", "600519.SS"),
            ("sz000001", "000001.SZ"),
            ("sh000001", "000001.SS"),
            ("sz399001", "399001.SZ"),
            ("bj920047", "920047.BJ"),
        ] {
            let mut t = tick("中文", 5);
            t.key = format!("5:{id}");
            assert_eq!(query_symbol(&t, true).as_deref(), Some(code));
        }
    }
}
