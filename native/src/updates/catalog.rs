//! Device-independent presentation data, never actions, URLs or trade settings.
use super::*;
use crate::{ai::PROVIDERS, indicators::Indicators};
use std::collections::{HashMap, HashSet};

pub(crate) const CACHE: &str = "signed-content-v1";
pub(crate) const BUNDLED: &[u8] = include_bytes!("../../../updates/catalog.json");
const RAW: &str = "https://raw.githubusercontent.com/450326/okx/main/updates/catalog.json";
const FALLBACK: &str =
    "https://api.github.com/repos/450326/okx/contents/updates/catalog.json?ref=main";

fn content_version<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Version, D::Error> {
    use serde::de::Error;
    let version = Version::parse(&String::deserialize(d)?).map_err(D::Error::custom)?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || version < Version::new(2, 1, 0)
        || [version.major, version.minor, version.patch]
            .iter()
            .any(|n| *n > 65535)
    {
        return Err(D::Error::custom("unsupported content version"));
    }
    Ok(version)
}
type Text = [String; 4];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Catalog {
    schema: String,
    #[serde(deserialize_with = "content_version")]
    pub version: Version,
    pub features: features::Features,
    filter_revision: u32,
    pub sequence: u32,
    pub majors: Vec<String>,
    pub aliases: HashMap<String, Vec<String>>,
    pub collections: Vec<Collection>,
    pub charts: Vec<Chart>,
    pub themes: Vec<Theme>,
    pub news: Vec<Topic>,
    pub prompts: Vec<Card>,
    pub models: HashMap<String, Vec<String>>,
    pub copy: CopyText,
    pub guides: Vec<Card>,
}
#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Collection {
    pub name: Text,
    pub symbols: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Chart {
    pub name: Text,
    enabled: [bool; 7],
    params: [usize; 8],
}
impl Chart {
    pub fn settings(&self) -> Indicators {
        Indicators {
            enabled: self.enabled,
            params: self.params,
        }
    }
}
#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Topic {
    pub name: Text,
    terms: Vec<String>,
}
impl Topic {
    pub fn matches(&self, title: &str, summary: &str) -> bool {
        let text = format!("{title} {summary}").to_lowercase();
        self.terms.iter().any(|q| text.contains(&q.to_lowercase()))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Theme {
    pub id: String,
    pub name: Text,
    pub dark: String,
    pub light: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Card {
    pub name: Text,
    pub body: Text,
}
// Explicit slots prevent changing confirmations, errors, units or risk warnings.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CopyText {
    pub search: Text,
    pub sort: Text,
    pub filters: Text,
    pub chart: Text,
    pub news: Text,
    pub empty: Text,
    pub analysis: Text,
    pub prompt: Text,
    pub guides: Text,
}
fn printable(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s == s.trim()
        && s.chars().count() <= max
        && !s.contains("://")
        && !s.contains("www.")
        && s.chars()
            .all(|c| c.is_alphanumeric() || " ,.!?'/-+%()·、，。！？（）「」・".contains(c))
}
fn localized(t: &Text, n: usize) -> bool {
    t.iter().all(|s| printable(s, n))
}
fn symbol(s: &str) -> bool {
    (1..=20).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}
fn unique(list: &[String], max: usize, valid: impl Fn(&str) -> bool) -> bool {
    let mut seen = HashSet::new();
    (1..=max).contains(&list.len()) && list.iter().all(|s| valid(s) && seen.insert(s))
}
fn accent(s: &str, dark: bool) -> bool {
    if s.len() != 7 || !s.starts_with('#') || !s[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    // Only the accent may change. Require contrast against both text and surfaces.
    let channel = |i| {
        let c = u8::from_str_radix(&s[i..i + 2], 16).unwrap() as f64 / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
    if dark {
        luminance >= 0.32
    } else {
        luminance <= 0.14
    }
}
impl Default for Catalog {
    fn default() -> Self {
        Self::bundled()
    }
}
impl Catalog {
    pub fn inspect(bytes: &[u8]) -> Result<Self> {
        Self::parse(bytes, &B64.decode(PUBLIC_KEY.trim()).context(BAD)?)
    }
    fn parse(bytes: &[u8], key: &[u8]) -> Result<Self> {
        let doc: Self = serde_json::from_slice(&verified(bytes, key)?).context(BAD)?;
        doc.features.validate()?;
        ensure!(
            doc.schema == "okx.content.v1"
                && doc.filter_revision == doc.features.revision
                && doc.sequence >= 9,
            BAD
        );
        ensure!(
            unique(&doc.majors, 48, symbol)
                && doc.aliases.len() <= 200
                && doc
                    .aliases
                    .iter()
                    .all(|(k, v)| symbol(k) && unique(v, 12, |s| printable(s, 32)))
                && doc.collections.len() <= 12
                && doc
                    .collections
                    .iter()
                    .all(|g| localized(&g.name, 18) && unique(&g.symbols, 100, symbol)),
            BAD
        );
        ensure!(
            doc.charts.len() <= 4
                && doc.charts.iter().all(|p| localized(&p.name, 12)
                    && p.settings().valid()
                    && p.enabled.contains(&true)),
            BAD
        );
        let mut ids = HashSet::new();
        ensure!(
            doc.themes.len() <= 3
                && doc.themes.iter().all(|t| (1..=18).contains(&t.id.len())
                    && t.id
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    && ids.insert(t.id.as_str())
                    && localized(&t.name, 12)
                    && accent(&t.dark, true)
                    && accent(&t.light, false)),
            BAD
        );
        ensure!(
            doc.news.len() <= 4
                && doc
                    .news
                    .iter()
                    .all(|t| localized(&t.name, 12) && unique(&t.terms, 24, |s| printable(s, 36))),
            BAD
        );
        ensure!(
            doc.models.iter().all(
                |(p, names)| PROVIDERS.iter().any(|provider| provider.0 == p)
                    && unique(names, 6, |m| (1..=80).contains(&m.len())
                        && !m.contains("..")
                        && !m.contains("//")
                        && m.as_bytes()[0].is_ascii_alphanumeric()
                        && m.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-_:".contains(&b)))
            ),
            BAD
        );
        ensure!(
            doc.prompts.len() <= 4
                && doc
                    .prompts
                    .iter()
                    .all(|p| localized(&p.name, 16) && localized(&p.body, 400))
                && doc.guides.len() <= 8
                && doc
                    .guides
                    .iter()
                    .all(|p| localized(&p.name, 54) && localized(&p.body, 320)),
            BAD
        );
        let c = &doc.copy;
        ensure!(
            [
                &c.search,
                &c.sort,
                &c.filters,
                &c.chart,
                &c.news,
                &c.empty,
                &c.analysis,
                &c.prompt,
                &c.guides
            ]
            .into_iter()
            .all(|v| localized(v, 48)),
            BAD
        );
        Ok(doc)
    }
    pub fn bundled() -> Self {
        Self::inspect(BUNDLED).expect("bundled content must pass signature and schema checks")
    }
    pub fn load(store: &crate::store::Store) -> Self {
        let baseline = Self::bundled();
        store
            .get::<String>(CACHE)
            .ok()
            .flatten()
            .and_then(|s| Self::inspect(s.as_bytes()).ok())
            .filter(|c| c.version > baseline.version)
            .unwrap_or(baseline)
    }
    pub fn fetch(cancel: &AtomicBool) -> Result<(Self, String)> {
        let bytes = fetch_index([RAW, FALLBACK], cancel)?;
        let doc = Self::inspect(&bytes)?;
        Ok((doc, String::from_utf8(bytes).context(BAD)?))
    }
}
impl Job {
    pub fn catalog() -> Self {
        Self::spawn(|cancel, _| {
            let (doc, wire) = Catalog::fetch(cancel)?;
            Ok(Event::Catalog(Box::new(doc), wire))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn source() -> Value {
        let mut source: Value =
            serde_json::from_slice(include_bytes!("../../../updates/content.json")).unwrap();
        source["features"] =
            serde_json::from_slice(include_bytes!("../../../updates/market-views.json")).unwrap();
        let records: Vec<Value> =
            serde_json::from_slice(include_bytes!("../../../updates/versions.json")).unwrap();
        source["sequence"] = json!(
            8 + records
                .iter()
                .position(|r| r["version"] == source["version"])
                .unwrap()
        );
        source
    }
    #[test]
    fn content_is_signed_and_bounded() {
        let raw = verified(BUNDLED, &B64.decode(PUBLIC_KEY.trim()).unwrap()).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap(), source());
        let live = Catalog::inspect(BUNDLED).unwrap();
        assert!(live.version >= Version::new(2, 1, 0));
        for other in [
            include_bytes!("../../../updates/native.json").as_slice(),
            include_bytes!("../../../updates/features.json").as_slice(),
        ] {
            assert!(Catalog::inspect(other).is_err());
        }
        assert!(Catalog::parse(BUNDLED, &[0; 32]).is_err());
        assert!(Catalog::inspect(&BUNDLED[..BUNDLED.len() / 2]).is_err());
        assert!(Catalog::inspect(&vec![b'x'; MAX_INDEX as usize + 1]).is_err());
    }
    #[test]
    fn reject_signed_commands_and_unsafe_content() {
        let doc = source();
        let (ok, key) = crate::updates::tests::signed(&doc);
        assert!(Catalog::parse(&ok, &key).is_ok());
        for (field, value) in [
            ("schema", json!("okx.content.v2")),
            ("version", json!("2.0.0-alpha.42")),
            ("version", json!("2.1.1+abc")),
            ("filter_revision", json!(0)),
            ("sequence", json!(2)),
            (
                "features",
                json!({"schema":"okx.market-views.v1","revision":1,"views":[],"trade":true}),
            ),
            ("trade", json!({"gear":2000})),
            ("base_url", json!("https://example.invalid")),
            ("majors", json!(["BTC", "BTC"])),
            ("aliases", json!({"ETH":["ab\u{202e}cd"]})),
            (
                "collections",
                json!([{"name":["A","B","C","D"],"symbols":["../../file"]}]),
            ),
            ("models", json!({"OpenAI GPT":["https://example.invalid"]})),
            ("models", json!({"unknown":["abc"]})),
            (
                "prompts",
                json!([{"name":["A","B","C","D"],"body":["a","b","c","d"],"send":true}]),
            ),
            (
                "charts",
                json!([{"name":["A","B","C","D"],"enabled":[true,false,false,true,false,true,false],"params":[0,10,6,12,20,20,10,30]}]),
            ),
            (
                "themes",
                json!([{"id":"one","name":["A","B","C","D"],"dark":"#0d1016","light":"#FFFFFF"}]),
            ),
            (
                "news",
                json!([{"name":["A","B","C","D"],"terms":["javascript:alert"]}]),
            ),
        ] {
            let mut invalid = doc.clone();
            invalid[field] = value;
            let (bytes, key) = crate::updates::tests::signed(&invalid);
            assert!(Catalog::parse(&bytes, &key).is_err(), "{field}");
        }
        let mut invalid = doc;
        invalid["copy"]["confirm"] = json!(["A", "B", "C", "D"]);
        let (bytes, key) = crate::updates::tests::signed(&invalid);
        assert!(Catalog::parse(&bytes, &key).is_err());
    }
    #[test]
    #[ignore = "requires the published signed content channel"]
    fn verify_live_catalog() {
        let (doc, _) = Catalog::fetch(&AtomicBool::new(false)).unwrap();
        assert!(doc.version >= Catalog::bundled().version);
        println!("Verified signed live content {}", doc.version);
    }
}
