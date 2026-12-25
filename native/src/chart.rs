use crate::{market::Bar, time_label, MainWindow};
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};
const W: i32 = 960;
const H: i32 = 448;
struct Canvas(SharedPixelBuffer<Rgb8Pixel>);
impl Canvas {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
        let pixels = self.0.make_mut_slice();
        for r in y.max(0)..(y + h).min((pixels.len() as i32) / W) {
            let start = (r * W + x.clamp(0, W)) as usize;
            let end = (r * W + (x + w).clamp(0, W)) as usize;
            if start < end {
                pixels[start..end].fill(c.into());
            }
        }
    }
    fn line(&mut self, x: i32, y: i32, tx: i32, ty: i32, c: [u8; 3]) {
        let steps = (tx - x).abs().max((ty - y).abs()).max(1);
        for i in 0..=steps {
            self.rect(x + (tx - x) * i / steps, y + (ty - y) * i / steps, 3, 3, c);
        }
    }
}
fn price(v: f64) -> String {
    let digits = if v >= 1000. {
        1
    } else if v >= 1. {
        3
    } else {
        7
    };
    format!("{v:.digits$}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}
pub fn draw(
    ui: &MainWindow,
    data: &[Bar],
    count: usize,
    offset: usize,
    indicators: &crate::indicators::Indicators,
) {
    let end = data.len().saturating_sub(offset);
    let start = end.saturating_sub(count);
    let bars = &data[start..end];
    if ui.get_desktop() {
        // Keep the crosshair tied to the visible slice, including after pan and zoom.
        ui.set_candle_labels(slint::ModelRc::new(slint::VecModel::from(
            bars.iter()
                .map(|bar| {
                    format!(
                        "{}    O {}    H {}    L {}    C {}    V {}",
                        time_label(bar.ts),
                        price(bar.open),
                        price(bar.high),
                        price(bar.low),
                        price(bar.close),
                        price(bar.volume)
                    )
                    .into()
                })
                .collect::<Vec<slint::SharedString>>(),
        )));
    }
    let Some(last) = bars.last() else {
        ui.set_chart(Image::default());
        ui.set_chart_info("等待 K 线数据".into());
        ui.set_chart_high("".into());
        ui.set_chart_low("".into());
        return;
    };
    let lines = indicators.calculate(&data[..end]);
    let mut hi = bars.iter().map(|b| b.high).fold(f64::MIN, f64::max);
    let mut lo = bars.iter().map(|b| b.low).fold(f64::MAX, f64::min);
    for line in &lines {
        for &v in line.values[start..end]
            .iter()
            .flatten()
            .filter(|v| v.is_finite())
        {
            hi = hi.max(v);
            lo = lo.min(v);
        }
    }
    if ui.get_desktop() {
        let times: Vec<slint::SharedString> = [0, bars.len() / 2, bars.len() - 1]
            .map(|i| time_label(bars[i].ts).into())
            .to_vec();
        ui.set_axis_times(slint::ModelRc::new(slint::VecModel::from(times)));
        let ticks: Vec<slint::SharedString> = (1..4)
            .map(|i| price(hi - (hi - lo) * f64::from(i) / 4.).into())
            .collect();
        ui.set_axis_labels(slint::ModelRc::new(slint::VecModel::from(ticks)));
    }
    ui.set_chart_top(hi.to_string().into());
    ui.set_chart_bottom(lo.to_string().into());
    let vol = bars.iter().map(|b| b.volume).fold(0.00001, f64::max);
    let light = ui.get_light();
    let mut canvas = Canvas(SharedPixelBuffer::new(W as _, H as _));
    let grid = if light { [218, 224, 232] } else { [38, 45, 56] };
    canvas.rect(
        0,
        0,
        W,
        H,
        if light { [244, 246, 249] } else { [13, 16, 22] },
    );
    for i in 0..=4 {
        canvas.rect(0, 12 + i * 80, W, 2, grid);
        canvas.rect(i * W / 4, 0, 1, H, grid);
    }
    let y = |v: f64| {
        if hi == lo {
            170
        } else {
            12 + ((hi - v) / (hi - lo) * 320.).clamp(0., 320.) as i32
        }
    };
    let width = W / bars.len() as i32;
    let mut prev = vec![None; lines.len()];
    let mut info = String::new();
    for (i, bar) in bars.iter().enumerate() {
        let x = ((i * 2 + 1) * W as usize / (bars.len() * 2)) as i32;
        let color = if bar.close >= bar.open {
            if light {
                [0, 137, 97]
            } else {
                [50, 219, 158]
            }
        } else {
            [244, 85, 111]
        };
        canvas.rect(
            x - 1,
            y(bar.high),
            2,
            (y(bar.low) - y(bar.high)).max(2),
            color,
        );
        let w = (width * 7 / 10).clamp(3, 26);
        canvas.rect(
            x - w / 2,
            y(bar.open.max(bar.close)),
            w,
            (y(bar.close) - y(bar.open)).abs().max(3),
            color,
        );
        let volume = (bar.volume / vol * 84.) as i32;
        if indicators.enabled[6] {
            canvas.rect(x - w / 2, H - volume, w, volume, color);
        }
        for (j, line) in lines.iter().enumerate() {
            let Some(v) = line.values[start + i].filter(|v| v.is_finite()) else {
                prev[j] = None;
                continue;
            };
            if line.dots {
                canvas.rect(x - 2, y(v) - 2, 5, 5, line.color);
            } else if let Some((px, py)) = prev[j] {
                canvas.line(px, py, x, y(v), line.color);
            }
            prev[j] = Some((x, y(v)));
            if i + 1 == bars.len() {
                info.push_str(&format!("  {} {}", line.title, price(v)));
            }
        }
    }
    ui.set_chart_high(price(hi).into());
    ui.set_chart_low(price(lo).into());
    ui.set_chart_info(format!("{} ·{}", time_label(last.ts), info).into());
    ui.set_chart(Image::from_rgb8(canvas.0));
}

pub(crate) fn draw_equity(
    ui: &MainWindow,
    samples: &[(i64, rust_decimal::Decimal)],
    current: rust_decimal::Decimal,
    at: i64,
) {
    use rust_decimal::prelude::ToPrimitive;
    let days = [1i64, 7, 30, 90, 365][ui.get_curve_range().clamp(0, 4) as usize];
    let start = at - days * 86400;
    let points = &samples[samples.partition_point(|(ts, _)| *ts < start)
        ..samples.partition_point(|(ts, _)| *ts < at)];
    let Some(&(first, base)) = points.first() else {
        ui.set_curve(Image::default());
        ui.set_curve_info("等待权益数据".into());
        ui.set_curve_start("".into());
        ui.set_curve_end("".into());
        return;
    };
    ui.set_curve_start(crate::time_label(first).into());
    ui.set_curve_end(crate::time_label(at).into());
    let net = current.checked_sub(base);
    let rate = net
        .and_then(|v| v.checked_div(base))
        .and_then(|r| r.checked_mul(100.into()));
    let amount = |v: Option<rust_decimal::Decimal>| {
        v.map(|n| crate::book::fmt(n, 2))
            .unwrap_or_else(|| "—".into())
    };
    ui.set_curve_info(
        format!(
            "{}  ·  {} USDT  ·  {}",
            crate::time_label(first),
            amount(net),
            if base > rust_decimal::Decimal::ZERO && rate.is_some() {
                format!("{}%", amount(rate))
            } else {
                "—".into()
            }
        )
        .into(),
    );
    const H_CURVE: i32 = 218;
    let mut canvas = Canvas(SharedPixelBuffer::new(W as _, H_CURVE as _));
    let light = ui.get_light();
    canvas.rect(
        0,
        0,
        W,
        H_CURVE,
        if light { [244, 246, 249] } else { [13, 16, 22] },
    );
    for i in 0..=3 {
        canvas.rect(
            0,
            13 + i * 64,
            W,
            2,
            if light { [221, 226, 235] } else { [38, 45, 56] },
        );
    }
    let last = current.to_f64().unwrap_or_default();
    let (low, high) = points.iter().fold((last, last), |(lo, hi), p| {
        let n = p.1.to_f64().unwrap_or(last);
        (lo.min(n), hi.max(n))
    });
    let color = if current >= base {
        if light {
            [0, 123, 85]
        } else {
            [50, 219, 158]
        }
    } else if light {
        [192, 46, 76]
    } else {
        [255, 104, 125]
    };
    let mut prev = None;
    for (ts, value) in points.iter().copied().chain(std::iter::once((at, current))) {
        let x = ((ts - first) * i64::from(W - 5) / (at - first)) as i32;
        let y = if high == low {
            H_CURVE / 2
        } else {
            12 + ((high - value.to_f64().unwrap_or(last)) / (high - low) * 192.).round() as i32
        };
        if let Some((px, py)) = prev {
            canvas.line(px, py, x, y, color);
        }
        prev = Some((x, y));
    }
    ui.set_curve(Image::from_rgb8(canvas.0));
}
