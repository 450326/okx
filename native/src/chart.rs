use crate::{market::Bar, time_label, MainWindow};
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};
const W: i32 = 960;
const H: i32 = 448;
struct Canvas(SharedPixelBuffer<Rgb8Pixel>);
impl Canvas {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
        let pixels = self.0.make_mut_slice();
        for r in y.max(0)..(y + h).min(H) {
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
pub fn draw(ui: &MainWindow, data: &[Bar], count: usize, offset: usize) {
    let end = data.len().saturating_sub(offset);
    let start = end.saturating_sub(count);
    let bars = &data[start..end];
    let Some(last) = bars.last() else {
        ui.set_chart(Image::default());
        ui.set_chart_info("等待 K 线数据".into());
        ui.set_chart_high("".into());
        ui.set_chart_low("".into());
        return;
    };
    let hi = bars.iter().map(|b| b.high).fold(f64::MIN, f64::max);
    let lo = bars.iter().map(|b| b.low).fold(f64::MAX, f64::min);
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
    let mut prev = [None, None, None];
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
        canvas.rect(x - w / 2, H - volume, w, volume, color);
        for (j, (period, c)) in [
            (5, [220, 159, 55]),
            (10, [122, 140, 245]),
            (20, [186, 107, 221]),
        ]
        .into_iter()
        .enumerate()
        {
            let idx = start + i + 1;
            if idx >= period {
                let mean =
                    data[idx - period..idx].iter().map(|b| b.close).sum::<f64>() / period as f64;
                if let Some((px, py)) = prev[j] {
                    canvas.line(px, py, x, y(mean), c);
                }
                prev[j] = Some((x, y(mean)));
                if i + 1 == bars.len() {
                    info.push_str(&format!("  MA{period} {} ", price(mean)));
                }
            }
        }
    }
    ui.set_chart_high(price(hi).into());
    ui.set_chart_low(price(lo).into());
    ui.set_chart_info(format!("{} ·{}", time_label(last.ts), info).into());
    ui.set_chart(Image::from_rgb8(canvas.0));
}
