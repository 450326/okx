use super::*;

pub(super) fn calculator(
    long: bool,
    entry: &str,
    exit: &str,
    size: &str,
    leverage: &str,
) -> Result<Vec<Row>> {
    let (open, close, qty) = (number(entry)?, number(exit)?, number(size)?);
    let gear = leverage.parse::<u32>().context("请输入整数杠杆")?;
    ensure!((1..=2000).contains(&gear), "杠杆范围 1–2000");
    let order = Order {
        qty,
        leverage: gear,
        long,
        ..Default::default()
    };
    let margin = order.margin(open);
    let cost = order.fee(open, false) + order.fee(close, false);
    let pnl = if long {
        (close - open) * qty
    } else {
        (open - close) * qty
    } - cost;
    ensure!(margin > D::ZERO, "金额精度无效");
    let rate = pnl
        .checked_div(margin)
        .and_then(|n| n.checked_mul(D::from(100)))
        .context("金额超出范围")?;
    Ok(vec![
        metric("名义价值", fmt(open * qty, 8)),
        metric("保证金", fmt(margin, 8)),
        metric("双边手续费", fmt(cost, 8)),
        metric("预估净盈亏", fmt(pnl, 8)),
        metric("保证金收益率", format!("{}%", fmt(rate, 2))),
    ])
}

fn metric(label: &str, value: String) -> Row {
    Row {
        name: label.into(),
        value: value.into(),
        ..Default::default()
    }
}

pub(super) fn closed(bars: &[Bar], period: i32, now: i64) -> Result<&[Bar]> {
    let length = *[60, 300, 900, 1800, 3600, 14400, 86400]
        .get(period as usize)
        .context("无效周期")?;
    ensure!(bars.windows(2).all(|p| p[0].ts < p[1].ts), "K 线数据异常");
    let end = bars.partition_point(|b| b.ts.saturating_add(length) <= now);
    let slice = &bars[..end];
    ensure!(slice.len() >= 30, "至少需要 30 根已收盘 K 线，请刷新");
    ensure!(
        slice.iter().all(|b| [b.open, b.close, b.high, b.low]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
            && b.high >= b.open.max(b.close)
            && b.low <= b.open.min(b.close)),
        "K 线数据异常"
    );
    Ok(slice)
}

pub(super) fn study(bars: &[Bar], volume: f64, change: f64) -> Result<Vec<Row>> {
    ensure!(bars.len() >= 30, "K 线数据不足");
    let w = &bars[bars.len() - 20..];
    let high = w.iter().map(|b| b.high).fold(0., f64::max);
    let low = w.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let mean = |n: usize| w.iter().rev().take(n).map(|b| b.close).sum::<f64>() / n as f64;
    let (ma5, ma20) = (mean(5), mean(20));
    let last = w[19].close;
    let returns: Vec<_> = w
        .windows(2)
        .map(|v| (v[1].close / v[0].close).ln())
        .collect();
    let mu = returns.iter().sum::<f64>() / returns.len() as f64;
    let vol = (returns.iter().map(|v| (v - mu).powi(2)).sum::<f64>() / returns.len() as f64).sqrt();
    let mut up = 0.;
    let mut down = 0.;
    for pair in w[5..].windows(2) {
        let diff = pair[1].close - pair[0].close;
        up += diff.max(0.);
        down += (-diff).max(0.);
    }
    let rsi = if up + down == 0. {
        50.
    } else {
        up / (up + down) * 100.
    };
    let price = |v: f64| {
        let digits = if v >= 100. {
            3
        } else if v >= 1. {
            5
        } else {
            10
        };
        format!("{v:.digits$}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    let mut rows = vec![
        metric("24H 涨跌", format!("{change:+.2}%")),
        metric("24H 成交额", turnover(volume)),
        metric("20 周期高点", price(high)),
        metric("20 周期低点", price(low)),
        metric("MA 5 / 20", format!("{} / {}", price(ma5), price(ma20))),
        metric("偏离 MA20", format!("{:+.2}%", (last / ma20 - 1.) * 100.)),
        metric("RSI 14", format!("{rsi:.2}")),
        metric("单周期波动率", format!("{:.2}%", vol * 100.)),
    ];
    if high > low {
        rows.push(metric(
            "区间位置",
            format!("{:.1}%", 100. * (last - low) / (high - low)),
        ));
    }
    Ok(rows)
}

// Compute the signal after close, then transact at the following open. Strategies
// never receive credentials or order callbacks. Report a terminal exit at close.
pub(super) fn backtest(bars: &[Bar], strategy: usize) -> Result<Vec<Row>> {
    ensure!(bars.len() >= 30 && strategy < 3, "K 线数据不足");
    let mut indicators = Indicators::default();
    indicators.enabled = [false; 7];
    indicators.enabled[strategy] = true;
    indicators.params[1] = 20;
    let lines = indicators.calculate(bars);
    let (mut wealth, mut peak, mut dd) = (1.0f64, 1.0f64, 0.0f64);
    let (mut wins, mut count) = (0u32, 0u32);
    let mut entry = None;
    let fee = 0.0005;
    for i in 0..bars.len() - 1 {
        let Some(a) = lines[0].values[i] else {
            continue;
        };
        let Some(b) = lines[1].values[i] else {
            continue;
        };
        let (buy, sell) = if strategy == 2 {
            (
                bars[i].close < lines[2].values[i].context("指标无效")?,
                bars[i].close >= a,
            )
        } else {
            (a > b, a <= b)
        };
        let open = bars[i + 1].open;
        if entry.is_none() && buy {
            entry = Some(open);
        }
        if let Some(px) = entry {
            let exit = sell || i + 2 == bars.len();
            let mark = if sell { open } else { bars[i + 1].close };
            let factor = (mark / px) * (1. - fee) / (1. + fee);
            let equity = wealth * factor;
            ensure!(equity.is_finite() && equity > 0., "K 线数据异常");
            peak = peak.max(equity);
            dd = dd.max(1. - equity / peak);
            if exit {
                count += 1;
                wins += u32::from(factor > 1.);
                wealth = equity;
                entry = None;
            }
        }
    }
    let mut rows = vec![
        metric("样本 K 线", bars.len().to_string()),
        metric("完成交易", count.to_string()),
        metric("回测净收益", format!("{:+.2}%", (wealth - 1.) * 100.)),
        metric("最大回撤", format!("{:.2}%", dd * 100.)),
    ];
    if count > 0 {
        rows.push(metric(
            "胜率",
            format!("{:.1}%", 100. * wins as f64 / count as f64),
        ));
    }
    Ok(rows)
}
