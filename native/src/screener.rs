use crate::{
    market::{ashare, Tick, ASHARE},
    updates::catalog::Catalog,
};
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub group: i32,
    pub sort: i32,
    pub ascending: bool,
}

impl View {
    pub fn valid(self, source: usize) -> bool {
        (0..=4).contains(&self.sort)
            && match source {
                0 | 1 => (0..=3).contains(&self.group),
                2..=3 => (0..=1).contains(&self.group),
                ASHARE => self.sort <= 2 && (0..=4).contains(&self.group),
                _ => self == Self::default(),
            }
    }
    fn matches(self, t: &Tick, classes: &HashMap<String, bool>, content: &Catalog) -> bool {
        if t.source == ASHARE {
            return self.group == 0 || ashare::group(t.symbol()) == Some(self.group);
        }
        match self.group {
            0 => true,
            1 => t
                .label
                .split_once('/')
                .is_some_and(|(base, _)| content.majors.iter().any(|s| s == base)),
            2 | 3 => t.source <= 1 && classes.get(t.symbol()) == Some(&(self.group == 3)),
            _ => false,
        }
    }
    // Windows calls the last column marketValue. It represents price times
    // reported 24h volume, not market capitalization or the order notional.
    pub fn metric(self, t: &Tick) -> Option<f64> {
        match self.sort {
            3 => t.units,
            4 => t
                .units
                .and_then(|v| t.price.to_f64().map(|p| v * p))
                .filter(|v| v.is_finite()),
            _ => Some(t.volume),
        }
    }
    pub fn rows<'a>(
        self,
        ticks: &'a [Tick],
        classes: &HashMap<String, bool>,
        stars: &HashSet<String>,
        only_stars: bool,
        query: &str,
        content: &Catalog,
    ) -> Vec<&'a Tick> {
        let query = query.trim().to_lowercase();
        let mut matches = ticks
            .iter()
            .filter(|t| {
                (!only_stars || stars.contains(&t.key))
                    && self.matches(t, classes, content)
                    && (query.is_empty()
                        || t.label.to_lowercase().contains(&query)
                        || t.symbol().to_lowercase().contains(&query)
                        || (t.source == 1
                            && classes.get(t.symbol()) == Some(&true)
                            && t.symbol()
                                .strip_suffix("-USDT")
                                .and_then(|v| v.strip_prefix('X'))
                                .is_some_and(|symbol| {
                                    format!("{symbol}x").to_lowercase() == query
                                        || content.aliases.get(symbol).is_some_and(|names| {
                                            names.iter().any(|s| s.to_lowercase().contains(&query))
                                        })
                                }))
                        || (t.source < 4
                            && t.label
                                .split_once('/')
                                .and_then(|(base, _)| content.aliases.get(base))
                                .is_some_and(|names| {
                                    names.iter().any(|s| s.to_lowercase().contains(&query))
                                })))
            })
            .collect::<Vec<_>>();
        matches.sort_by(|a, b| {
            if a.source == ASHARE
                && b.source == ASHARE
                && self.group == 0
                && self == Self::default()
            {
                let pin = |t: &Tick| ashare::group(t.symbol()) != Some(1);
                let pinned = pin(a).cmp(&pin(b));
                if pinned != Ordering::Equal {
                    return pinned;
                }
            }
            let ord = match self.sort {
                1 => a.change.total_cmp(&b.change),
                2 => a.price.cmp(&b.price),
                _ => match (self.metric(a), self.metric(b)) {
                    (Some(l), Some(r)) => l.total_cmp(&r),
                    (Some(_), None) => return Ordering::Less,
                    (None, Some(_)) => return Ordering::Greater,
                    _ => Ordering::Equal,
                },
            };
            (if self.ascending { ord } else { ord.reverse() }).then_with(|| a.key.cmp(&b.key))
        });
        matches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tick(name: &str, price: i64, volume: f64, units: Option<f64>, change: f64) -> Tick {
        Tick {
            key: format!("0:{name}-USDT-SWAP"),
            label: format!("{name}/USDT"),
            price: price.into(),
            volume,
            units,
            change,
            source: 0,
        }
    }
    #[test]
    fn filters_are_composable_and_do_not_guess_stock_symbols() {
        let ticks = [
            tick("BTC", 2, 10., Some(9.), -1.),
            tick("AAPL", 3, 20., Some(3.), 2.),
            tick("AAPLX", 5, 24., None, 3.),
        ];
        let classes = HashMap::from([
            (ticks[0].symbol().into(), false),
            (ticks[1].symbol().into(), true),
        ]);
        let stars = HashSet::from([ticks[1].key.clone()]);
        let data = Catalog::bundled();
        assert_eq!(
            View::default().rows(&ticks, &classes, &stars, false, "大饼", &data)[0].label,
            "BTC/USDT"
        );
        let mut v = View::default();
        for (g, want) in [(1, "BTC"), (2, "BTC"), (3, "AAPL")] {
            v.group = g;
            let filtered = v.rows(&ticks, &classes, &stars, false, "", &data);
            assert_eq!(filtered.len(), 1);
            assert_eq!(filtered[0].label, format!("{want}/USDT"));
        }
        assert_eq!(
            v.rows(&ticks, &classes, &stars, true, " aapl ", &data)
                .len(),
            1
        );
        assert!(v
            .rows(&ticks, &classes, &stars, true, "btc", &data)
            .is_empty());
        assert!(v.valid(1));
        assert!(!v.valid(2));
        assert!(v
            .rows(&ticks, &HashMap::new(), &stars, false, "", &data)
            .is_empty());
    }
    #[test]
    fn mainland_filters_search_stars_and_no_aliases() {
        let mut ticks = vec![];
        for (name, id) in [
            ("上证指数", "sh000001"),
            ("平安银行", "sz000001"),
            ("贵州茅台", "sh600519"),
            ("诺思兰德", "bj920047"),
            ("BTC/X", "sz300001"),
        ] {
            let mut t = tick(name, 10, 10., None, 1.);
            t.source = ASHARE;
            t.label = name.into();
            t.key = format!("5:{id}");
            ticks.push(t);
        }
        let data = Catalog::bundled();
        let stars = HashSet::from([ticks[1].key.clone()]);
        let classes = HashMap::new();
        let rows = |group, query: &str, star| {
            View {
                group,
                ..View::default()
            }
            .rows(&ticks, &classes, &stars, star, query, &data)
        };
        assert_eq!(rows(0, "000001", false).len(), 2);
        assert_eq!(rows(0, "000001", true)[0].label, "平安银行");
        assert_eq!(rows(1, "", false)[0].label, "上证指数");
        assert_eq!(rows(2, "SH600519", false)[0].label, "贵州茅台");
        assert_eq!(rows(3, "银行", false)[0].symbol(), "sz000001");
        assert_eq!(rows(4, "920047", false).len(), 1);
        assert!(rows(0, "大饼", false).is_empty());
        for (group, sort, ok) in [(4, 2, true), (5, 2, false), (4, 3, false), (0, 4, false)] {
            assert_eq!(
                View {
                    group,
                    sort,
                    ascending: false
                }
                .valid(ASHARE),
                ok
            );
        }
    }
    #[test]
    fn windows_sort_keys_keep_unknown_values_last() {
        let ticks = [
            tick("BTC", 2, 18., Some(5.), 5.),
            tick("ETH", 7, 14., Some(2.), -3.),
            tick("SOL", 3, 8., None, 1.),
        ];
        let data = Catalog::bundled();
        for (sort, descending, ascending) in [(0, 0, 2), (1, 0, 1), (2, 1, 0), (3, 0, 1), (4, 1, 0)]
        {
            for (asc, want) in [(false, descending), (true, ascending)] {
                let v = View {
                    group: 0,
                    sort,
                    ascending: asc,
                };
                let rows = v.rows(&ticks, &HashMap::new(), &HashSet::new(), false, "", &data);
                assert_eq!(rows[0].key, ticks[want].key);
                if sort >= 3 {
                    assert_eq!(rows.last().unwrap().key, ticks[2].key)
                }
            }
        }
        let old: Tick = serde_json::from_str(
            r#"{"key":"0:B","label":"B","price":"1","volume":2,"change":0,"source":0}"#,
        )
        .unwrap();
        assert_eq!(old.units, None);
    }
}

#[test]
fn spot_tokenized_list_uses_exchange_metadata_and_supports_on_chain_names() {
    let data = serde_json::json!([
        {"instId":"XAAPL-USDT","baseCcy":"XAAPL","quoteCcy":"USDT","state":"live","instType":"SPOT","instCategory":"3"},
        {"instId":"XRP-USDT","baseCcy":"XRP","quoteCcy":"USDT","state":"live","instType":"SPOT","instCategory":"1"}
    ]);
    let catalog = crate::market::spot_catalog(data.as_array().unwrap());
    let ticks = ["XAAPL", "XRP", "XUNKNOWN"].map(|name| Tick {
        key: format!("1:{name}-USDT"),
        source: 1,
        label: format!("{name}/USDT"),
        price: 100.into(),
        volume: 20.,
        units: None,
        change: 0.,
    });
    let view = View {
        group: 3,
        ..View::default()
    };
    for q in ["", "aapl", "AAPLx", "XAAPL"] {
        let data = Catalog::bundled();
        let r = view.rows(&ticks, &catalog.classes, &HashSet::new(), false, q, &data);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].symbol(), "XAAPL-USDT");
    }
}
