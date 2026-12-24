//! Main-chart indicators follow the Windows 1.1.1 initialization and warm-up rules.
use crate::market::Bar;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Indicators {
    pub enabled: [bool; 7],
    // Multipliers are stored in tenths so repeated +/- taps are reversible.
    pub params: [usize; 8],
}
impl Default for Indicators {
    fn default() -> Self {
        Self {
            enabled: [true, false, false, false, false, false, true],
            params: [5, 10, 12, 26, 20, 20, 10, 30],
        }
    }
}
pub(crate) const LABELS: [&str; 8] = [
    "MA 1",
    "MA 2",
    "EMA 1",
    "EMA 2",
    "BOLL N",
    "BOLL ×",
    "Supertrend N",
    "Supertrend ×",
];
type Color = [u8; 3];
pub(crate) struct Series {
    pub title: String,
    pub values: Vec<Option<f64>>,
    pub color: Color,
    pub dots: bool,
}
impl Indicators {
    pub fn valid(&self) -> bool {
        self.params
            .iter()
            .enumerate()
            .all(|(i, x)| Self::bounds(i).contains(x))
    }
    fn bounds(i: usize) -> std::ops::RangeInclusive<usize> {
        match i {
            5 | 7 => 1..=100,
            4 | 6 => 2..=150,
            _ => 1..=150,
        }
    }
    pub fn change(&mut self, index: usize, add: bool) {
        let p = &mut self.params[index];
        let bounds = Self::bounds(index);
        *p = if add {
            (*p + 1).min(*bounds.end())
        } else {
            p.saturating_sub(1).max(*bounds.start())
        };
    }
    pub fn display(&self, i: usize) -> String {
        if matches!(i, 5 | 7) {
            format!("{:.1}", self.params[i] as f64 / 10.)
        } else {
            self.params[i].to_string()
        }
    }
    pub fn calculate(&self, bars: &[Bar]) -> Vec<Series> {
        let mut out = Vec::new();
        let Some(first) = bars.first() else {
            return out;
        };
        let mut push = |title: String, values: Vec<Option<f64>>, color, dots| {
            out.push(Series {
                title,
                values,
                color,
                dots,
            });
        };
        let [ma, ema, boll, vwap, sar, trend, _] = self.enabled;
        let [a, b, c, d, n, k, atr, mul] = self.params;
        let mean = |slice: &[Bar]| slice.iter().map(|b| b.close).sum::<f64>() / slice.len() as f64;
        if ma {
            for (period, color) in [(a, [240, 185, 11]), (b, [224, 86, 253])] {
                let mut line = vec![None; bars.len()];
                for (i, window) in bars.windows(period).enumerate() {
                    line[i + period - 1] = Some(mean(window));
                }
                push(format!("MA{period}"), line, color, false);
            }
        }
        if ema {
            for (period, color) in [(c, [0, 192, 135]), (d, [255, 138, 0])] {
                let mut line = vec![None; bars.len()];
                if let Some(window) = bars.get(..period) {
                    let mut value = mean(window);
                    let alpha = 2. / (period + 1) as f64;
                    for (bar, point) in bars[period..].iter().zip(&mut line[period..]) {
                        value += alpha * (bar.close - value);
                        *point = Some(value);
                    }
                }
                push(format!("EMA{period}"), line, color, false);
            }
        }
        if boll {
            let mut lines: [Vec<Option<f64>>; 3] = std::array::from_fn(|_| vec![None; bars.len()]);
            for (i, window) in bars.windows(n).enumerate() {
                let mid = mean(window);
                let var = window.iter().map(|v| (v.close - mid).powi(2)).sum::<f64>() / n as f64;
                let delta = var.sqrt() * (k as f64 / 10.);
                for (line, value) in lines.iter_mut().zip([mid, mid + delta, mid - delta]) {
                    line[i + n - 1] = Some(value);
                }
            }
            for (i, values) in lines.into_iter().enumerate() {
                push(
                    ["BOLL", "UB", "LB"][i].into(),
                    values,
                    if i == 0 {
                        [240, 185, 11]
                    } else {
                        [125, 184, 255]
                    },
                    false,
                );
            }
        }
        if vwap {
            let (mut pv, mut volume) = (0., 0.);
            let values = bars
                .iter()
                .map(|v| {
                    pv += (v.high + v.low + v.close) / 3. * v.volume;
                    volume += v.volume;
                    (volume > 0.).then(|| pv / volume)
                })
                .collect();
            push("VWAP".into(), values, [38, 166, 154], false);
        }
        if sar && bars.len() >= 2 {
            let (mut rising, mut value, mut extreme, mut step) =
                (true, first.low, first.high, 0.02_f64);
            let mut values = vec![Some(value)];
            for (i, v) in bars.iter().enumerate().skip(1) {
                value += step * (extreme - value);
                if (rising && v.low < value) || (!rising && v.high > value) {
                    rising = !rising;
                    value = extreme;
                    extreme = if rising { v.high } else { v.low };
                    step = 0.02;
                } else {
                    extreme = if rising {
                        extreme.max(v.high)
                    } else {
                        extreme.min(v.low)
                    };
                }
                if i > 1 {
                    step = (step + 0.02).min(0.2);
                }
                values.push(Some(value));
            }
            push("SAR".into(), values, [255, 152, 0], true);
        }
        if trend {
            let mut up = vec![None; bars.len()];
            let mut down = up.clone();
            let (mut rising, mut upper, mut lower) = (true, first.high, first.low);
            let mut ranges = Vec::with_capacity(bars.len());
            let mut sum = 0.;
            for (i, v) in bars.iter().enumerate() {
                let prev = bars[i.saturating_sub(1)].close;
                let tr = (v.high - v.low)
                    .max((v.high - prev).abs())
                    .max((v.low - prev).abs());
                ranges.push(tr);
                sum += tr;
                if i >= atr {
                    sum -= ranges[i - atr];
                }
                if i + 1 < atr {
                    continue;
                }
                let delta = sum / atr as f64 * (mul as f64 / 10.);
                let mid = (v.high + v.low) / 2.;
                if mid + delta < upper || prev > upper {
                    upper = mid + delta;
                }
                if mid - delta > lower || prev < lower {
                    lower = mid - delta;
                }
                if (rising && v.close < lower) || (!rising && v.close > upper) {
                    rising = !rising;
                }
                if rising {
                    up[i] = Some(lower)
                } else {
                    down[i] = Some(upper)
                }
            }
            push("ST+".into(), up, [0, 192, 135], false);
            push("ST-".into(), down, [246, 70, 93], false);
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warmup_and_windows_reference_values() {
        let config = Indicators {
            enabled: [true; 7],
            params: [2, 3, 2, 3, 2, 20, 2, 30],
        };
        let bars: Vec<_> = [1., 2., 3., 4.]
            .into_iter()
            .enumerate()
            .map(|(i, p)| Bar {
                ts: i as i64,
                open: p,
                close: p,
                high: p + 1.,
                low: p - 1.,
                volume: i as f64,
            })
            .collect();
        let lines = config.calculate(&bars);
        assert_eq!(lines.len(), 11);
        assert_eq!(lines[0].values, vec![None, Some(1.5), Some(2.5), Some(3.5)]);
        assert_eq!(lines[2].values, vec![None, None, Some(2.5), Some(3.5)]);
        assert_eq!(lines[5].values[1], Some(2.5));
        assert_eq!(lines[6].values[1], Some(0.5));
        assert_eq!(lines[7].values[0], None);
        assert_eq!(lines[7].values[3], Some(20. / 6.));
        assert_eq!(lines[8].values[1], Some(0.04));
        assert_eq!(lines[9].values[1], Some(0.));
        assert!(lines[10].values.iter().all(Option::is_none));
        assert!(config.calculate(&[]).is_empty());
    }
    #[test]
    fn preferences_are_bounded_and_round_trip() {
        let mut config = Indicators::default();
        for _ in 0..200 {
            config.change(5, false);
            config.change(6, true);
        }
        assert_eq!(config.params[6], 150);
        assert_eq!(config.display(5), "0.1");
        assert_eq!(
            config,
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap()
        );
        assert!(config.valid());
        config.params[0] = 0;
        assert!(!config.valid());
    }
}
