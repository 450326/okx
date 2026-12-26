//! Signed read-only market views. No executable content, trading settings or URLs.
use super::*;
use crate::market::Tick;

const RAW: &str = "https://raw.githubusercontent.com/450326/okx/main/updates/features.json";
const FALLBACK: &str =
    "https://api.github.com/repos/450326/okx/contents/updates/features.json?ref=main";
pub(crate) const CACHE: &str = "signed-market-views-v1";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Features {
    schema: String,
    pub revision: u32,
    pub views: Vec<MarketView>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MarketView {
    name: [String; 4],
    rank: Rank,
    #[serde(default)]
    threshold: u16,
    limit: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Rank {
    Gainers,
    Decliners,
    Movers,
    Turnover,
}

impl MarketView {
    pub fn label(&self, language: i32) -> &str {
        &self.name[language.clamp(0, 3) as usize]
    }
    pub fn filter(&self, rows: &mut Vec<&Tick>) {
        let score = |t: &Tick| match self.rank {
            Rank::Gainers => t.change,
            Rank::Decliners => -t.change,
            Rank::Movers => t.change.abs(),
            Rank::Turnover => t.volume,
        };
        rows.retain(|t| {
            let s = score(t);
            s.is_finite() && s > self.threshold as f64
        });
        rows.sort_by(|a, b| {
            score(b)
                .total_cmp(&score(a))
                .then_with(|| a.key.cmp(&b.key))
        });
        rows.truncate(self.limit);
    }
}

impl Features {
    pub fn inspect(bytes: &[u8]) -> Result<Self> {
        let key = B64.decode(PUBLIC_KEY.trim()).context(BAD)?;
        Self::parse(bytes, &key)
    }

    fn parse(bytes: &[u8], key: &[u8]) -> Result<Self> {
        let doc: Self = serde_json::from_slice(&verified(bytes, key)?).context(BAD)?;
        ensure!(
            doc.schema == "okx.market-views.v1"
                && doc.revision > 0
                && doc.views.len() <= 8
                && doc.views.iter().all(|v| (1..=100).contains(&v.limit)
                    && v.threshold <= 1000
                    && v.name
                        .iter()
                        .all(|s| (1..=30).contains(&s.trim().chars().count())
                            && s.chars()
                                .all(|c| c.is_alphanumeric() || " -+.%/".contains(c)))),
            BAD
        );
        Ok(doc)
    }
}

impl Job {
    pub fn features() -> Self {
        Self::spawn(|cancel, _| {
            let bytes = fetch_index([RAW, FALLBACK], cancel)?;
            let doc = Features::inspect(&bytes)?;
            Ok(Event::Features(doc, String::from_utf8(bytes).context(BAD)?))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn published_features_are_signed_and_match_the_source() {
        let data = include_bytes!("../../../updates/features.json");
        let raw = verified(data, &B64.decode(PUBLIC_KEY.trim()).unwrap()).unwrap();
        let source = include_bytes!("../../../updates/market-views.json");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&raw).unwrap(),
            serde_json::from_slice::<serde_json::Value>(source).unwrap()
        );
        assert!(Features::inspect(data).is_ok());
        assert!(Features::inspect(include_bytes!("../../../updates/native.json")).is_err());
    }

    #[test]
    fn restrict_hot_updates_to_bounded_read_only_views() {
        let view = json!({"name":["快涨","Gains","上昇","상승"], "rank":"gainers","threshold":2,"limit":1});
        let valid = json!({"schema":"okx.market-views.v1","revision":3,"views":[view]});
        let (bytes, key) = crate::updates::tests::signed(&valid);
        let features = Features::parse(&bytes, &key).unwrap();
        let tick = |value| Tick {
            key: format!("0:{value}"),
            label: String::new(),
            source: 0,
            price: 1.into(),
            volume: 0.,
            units: None,
            change: value,
        };
        let ticks = [tick(-10.), tick(6.), tick(2.), tick(8.)];
        let mut rows = ticks.iter().collect();
        features.views[0].filter(&mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].change, 8.);
        assert!(Features::parse(&bytes, &[0; 32]).is_err());
        for (field, value) in [
            ("limit", json!(101)),
            ("rank", json!("execute")),
            ("order", json!(true)),
            ("name", json!(["x", "y", "z", "\n"])),
        ] {
            let mut invalid = valid.clone();
            invalid["views"][0][field] = value;
            let (bytes, key) = crate::updates::tests::signed(&invalid);
            assert!(Features::parse(&bytes, &key).is_err());
        }
    }
}
