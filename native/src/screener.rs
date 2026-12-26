use crate::{market::Tick, updates::catalog::Catalog};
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
                0 => (0..=3).contains(&self.group),
                1..=3 => (0..=1).contains(&self.group),
                _ => self == Self::default(),
            }
    }
    fn matches(self, t: &Tick, classes: &HashMap<String, bool>, content: &Catalog) -> bool {
        match self.group {
            0 => true,
            1 => t
                .label
                .split_once('/')
                .is_some_and(|(base, _)| content.majors.iter().any(|s| s == base)),
            2 | 3 => t.source == 0 && classes.get(t.symbol()) == Some(&(self.group == 3)),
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
                        || (t.source != 4
                            && t.label
                                .split_once('/')
                                .and_then(|(base, _)| content.aliases.get(base))
                                .is_some_and(|names| {
                                    names.iter().any(|s| s.to_lowercase().contains(&query))
                                })))
            })
            .collect::<Vec<_>>();
        matches.sort_by(|a, b| {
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
        assert!(!v.valid(1));
        assert!(v
            .rows(&ticks, &HashMap::new(), &stars, false, "", &data)
            .is_empty());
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
