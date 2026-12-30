use crate::{
    book::{self, share, Book, Record},
    market::{Bar, BAR_SECONDS},
    session::Account,
};
use rust_decimal::{prelude::ToPrimitive, Decimal as D};

enum Source<'a> {
    Local(&'a Book),
    Connected(&'a Account),
}

pub(crate) struct Overlay<'a> {
    source: Source<'a>,
    market: &'a str,
    pub(super) levels: Vec<Level>,
}

pub(super) struct Level {
    pub value: f64,
    pub caption: String,
    pub color: Tone,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Tone {
    Gain,
    Loss,
    Liquidation,
}

impl Tone {
    pub fn rgb(self, light: bool) -> [u8; 3] {
        match (self, light) {
            (Self::Gain, true) => [0, 123, 85],
            (Self::Gain, false) => [50, 219, 158],
            (Self::Loss, true) => [192, 46, 76],
            (Self::Loss, false) => [255, 104, 125],
            (Self::Liquidation, true) => [184, 92, 0],
            (Self::Liquidation, false) => [255, 172, 60],
        }
    }
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct Executions {
    pub buy: Option<D>,
    pub sell: Option<D>,
}

impl<'a> Overlay<'a> {
    pub fn local(book: &'a Book, market: &'a str, rate: Option<D>) -> Self {
        let mut overlay = Self {
            source: Source::Local(book),
            market,
            levels: vec![],
        };
        if let Some(p) = book.positions.iter().find(|p| p.order.market == market) {
            // A-share candles use CNY, whereas the paper ledger settles in USDT.
            let convert = |price: D| price.checked_mul(rate?);
            overlay.position(
                convert(p.entry),
                p.isolated_liquidation().and_then(convert),
                Some(p.pnl()),
                "",
                if share::quote_key(market).is_some() {
                    " USDT"
                } else {
                    ""
                },
            );
        }
        overlay
    }

    pub fn connected(account: &'a Account, market: &'a str, direct: bool) -> Self {
        let mut overlay = Self {
            source: Source::Connected(account),
            market,
            levels: vec![],
        };
        if let Some(base) = market
            .strip_prefix("1:")
            .and_then(|id| id.strip_suffix("-USDT"))
        {
            if let Some(coin) = account
                .coins
                .get(base)
                .filter(|c| c.cash.is_some_and(|n| n > D::ZERO))
            {
                // OKX openAvgPx and spotUpl are USD. Use the same snapshot's
                // USDT valuation if available, otherwise show an approximation.
                let cost = if direct {
                    let usd_per_usdt = account
                        .coins
                        .get("USDT")
                        .and_then(|c| c.usd?.checked_div(c.equity?))
                        .filter(|r| *r > D::ZERO)
                        .unwrap_or(D::ONE);
                    coin.cost.and_then(|v| v.checked_div(usd_per_usdt))
                } else {
                    coin.cost
                };
                overlay.position(cost, None, coin.pnl, "", if direct { " USD" } else { "" });
            }
        } else {
            let matching = account
                .positions
                .iter()
                .filter(|item| item.market == market);
            let hedge = matching.clone().count() > 1;
            for item in matching {
                if let Some(p) = &item.position {
                    let side = if hedge {
                        account
                            .exposure
                            .iter()
                            .find(|e| e.id == item.id)
                            .map_or("", |e| if e.long { "多 " } else { "空 " })
                    } else {
                        ""
                    };
                    overlay.position(p.entry, p.liquidation, p.pnl, side, "");
                }
            }
        }
        overlay
    }

    fn position(
        &mut self,
        entry: Option<D>,
        liquidation: Option<D>,
        pnl: Option<D>,
        side: &str,
        unit: &str,
    ) {
        let mut add = |price: Option<D>, label: &str, detail: &str, color| {
            if let Some(price) = price.filter(|p| *p > D::ZERO) {
                let value = price.to_f64().unwrap();
                let digits = if value >= 100. {
                    2
                } else if value >= 1. {
                    4
                } else {
                    12
                };
                self.levels.push(Level {
                    value,
                    caption: format!("{side}{label} {}{detail}", book::fmt(price, digits)),
                    color,
                });
            }
        };
        let detail = pnl
            .map(|n| format!(" · 浮盈 {n:+.2}{unit}"))
            .unwrap_or_default();
        let color = if pnl.is_some_and(|v| v < D::ZERO) {
            Tone::Loss
        } else {
            Tone::Gain
        };
        let label = if unit == " USD" {
            "成本价 ≈"
        } else {
            "开仓价"
        };
        add(entry, label, &detail, color);
        add(liquidation, "强平", "", Tone::Liquidation);
    }

    pub(super) fn executions(&self, bars: &[Bar], period: usize) -> Vec<Executions> {
        let mut result: Vec<_> = bars.iter().map(|_| Executions::default()).collect();
        if bars.is_empty() {
            return result;
        }
        let Some(&seconds) = BAR_SECONDS.get(period) else {
            return result;
        };
        let stock = share::quote_key(self.market).is_some();
        let mut mark = |time: i64, buy: bool, price: D| {
            // Use a half-open interval even for the last visible candle. A later
            // trade must not stick to the right edge after a pan or a feed gap.
            let index = if stock && period >= 5 {
                let date = |ts: i64| ts.saturating_add(28800).div_euclid(86400);
                bars.binary_search_by_key(&date(time), |b| date(b.ts)).ok()
            } else if stock {
                // Intraday A-share vendors timestamp the end of each interval.
                let i = bars.partition_point(|b| b.ts <= time);
                bars.get(i)
                    .filter(|b| b.ts.saturating_sub(time) <= seconds)
                    .map(|_| i)
            } else {
                bars.partition_point(|b| b.ts <= time)
                    .checked_sub(1)
                    .filter(|&i| time < bars[i].ts.saturating_add(seconds))
            };
            if let Some(i) = index {
                let slot = if buy {
                    &mut result[i].buy
                } else {
                    &mut result[i].sell
                };
                // Multiple partial fills on one side share a glyph and show the latest price.
                *slot = Some(price);
            }
        };
        match self.source {
            Source::Local(book) => {
                for record in &book.history {
                    if record.market == self.market {
                        if let Some((buy, price)) = local_execution(record) {
                            mark(record.time, buy, price);
                        }
                    }
                }
            }
            Source::Connected(account) => {
                for fill in &account.fills {
                    if fill.market == self.market {
                        mark(fill.time_ms / 1000, fill.buy, fill.price);
                    }
                }
            }
        }
        result
    }
}

fn local_execution(record: &Record) -> Option<(bool, D)> {
    let r = record.receipt.as_ref()?;
    let price = r.price.filter(|p| *p > D::ZERO)?;
    if r.order.market != record.market || r.order.qty <= D::ZERO {
        return None;
    }
    // A close receipt keeps the original position direction and carries its entry.
    Some((r.order.long != r.entry.is_some(), price))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        book::{Kind, Order},
        session::{CurrencyBalance, Fill, Item, PositionData},
    };

    const SWAP: &str = "0:BTC-USDT-SWAP";
    const SPOT: &str = "1:BTC-USDT";

    fn order(market: &str, long: bool) -> Order {
        let spot = market == SPOT;
        Order {
            market: market.into(),
            long,
            kind: if spot { Kind::Spot } else { Kind::Swap },
            leverage: if spot { 1 } else { 5 },
            qty: 2.into(),
            ..Default::default()
        }
    }

    fn bars() -> Vec<Bar> {
        [120, 180, 300]
            .into_iter()
            .map(|ts| Bar {
                ts,
                open: 100.,
                close: 105.,
                low: 90.,
                high: 110.,
                volume: 1.,
            })
            .collect()
    }

    #[test]
    fn actual_receipts_include_short_cover_and_spot_sale_only() {
        let mut b = Book::default();
        let mut limit = order(SWAP, false);
        limit.limit = Some(115.into());
        b.place(limit, 100.into()).unwrap();
        b.cancel(1).unwrap();
        b.place(order(SWAP, false), 100.into()).unwrap();
        b.add_margin(2, 5.into()).unwrap();
        b.close(2, Some(D::ONE), 95.into(), "止盈").unwrap();
        b.place(order(SPOT, true), 100.into()).unwrap();
        b.close(3, None, 104.into(), "卖出").unwrap();
        for r in &mut b.history {
            r.time = 181;
        }
        let view = Overlay::local(&b, SWAP, Some(D::ONE));
        assert_eq!(b.history.iter().filter_map(local_execution).count(), 4);
        assert_eq!(
            view.executions(&bars(), 0)[1],
            Executions {
                buy: Some(95.into()),
                sell: Some(100.into())
            }
        );
        assert_eq!(view.levels[0].color, Tone::Gain);
        assert!(view.levels[1].value > 120.);
        let view = Overlay::local(&b, SPOT, Some(D::ONE));
        assert_eq!(
            view.executions(&bars(), 0)[1],
            Executions {
                buy: Some(100.into()),
                sell: Some(104.into())
            }
        );
        assert!(view.levels.is_empty());
        assert!(Overlay::local(&b, "2:BTCUSDT", Some(D::ONE))
            .executions(&bars(), 0)
            .iter()
            .all(|slot| *slot == Executions::default()));
    }

    #[test]
    fn isolated_lines_match_the_paper_engine_in_both_directions() {
        for long in [true, false] {
            for leverage in [5, 2000] {
                let mut b = Book::default();
                b.place(
                    Order {
                        leverage,
                        high_leverage: leverage > 50,
                        ..order(SWAP, long)
                    },
                    100.into(),
                )
                .unwrap();
                let liq = b.positions[0].isolated_liquidation().unwrap();
                let step = if long { D::new(1, 5) } else { D::new(-1, 5) };
                b.mark(SWAP, liq.round_dp(8) + step).unwrap();
                assert_eq!(b.positions.len(), 1);
                b.mark(SWAP, liq.round_dp(8) - step).unwrap();
                assert!(b.positions.is_empty());
                assert_eq!(local_execution(b.history.last().unwrap()).unwrap().0, !long);
            }
        }
        for o in [
            order(SPOT, true),
            Order {
                cross: true,
                ..order(SWAP, true)
            },
        ] {
            let mut b = Book::default();
            b.place(o, 100.into()).unwrap();
            assert!(b.positions[0].isolated_liquidation().is_none());
        }
    }

    #[test]
    fn exchange_fills_respect_product_gaps_period_and_pan_boundaries() {
        let mut a = Account::default();
        for time in [119, 120, 179, 180, 240, 299, 360] {
            a.fills.push(Fill {
                market: SWAP.into(),
                time_ms: time * 1000,
                price: time.into(),
                buy: time % 2 == 0,
            });
        }
        a.fills.push(Fill {
            market: SPOT.into(),
            time_ms: 192000,
            price: 5.into(),
            buy: true,
        });
        let view = Overlay::connected(&a, SWAP, true);
        let bars = bars();
        let rows = view.executions(&bars, 0);
        assert_eq!(
            rows[0],
            Executions {
                buy: Some(120.into()),
                sell: Some(179.into())
            }
        );
        assert_eq!(
            rows[1],
            Executions {
                buy: Some(180.into()),
                sell: None
            }
        );
        assert_eq!(rows[2], Executions::default());
        assert_eq!(view.executions(&bars[..1], 0), rows[..1]);
        assert_eq!(view.executions(&bars[2..], 1)[0].buy, Some(360.into()));
    }

    #[test]
    fn share_contract_and_token_use_separate_keys_and_the_cny_chart_scale() {
        let mut b = Book::default();
        let key = "5:sh600519";
        let contract = share::contract(key);
        b.place(order(&contract, true), 100.into()).unwrap();
        b.history[0].time = 170;
        let chart = Overlay::local(&b, &contract, Some(7.into()));
        assert_eq!(chart.levels[0].value, 700.);
        assert_eq!(chart.executions(&bars(), 0)[1].buy, Some(100.into()));
        assert!(Overlay::local(&b, key, Some(7.into())).levels.is_empty());
        assert!(Overlay::local(&b, &contract, None).levels.is_empty());
    }

    #[test]
    fn resting_order_only_marks_the_candle_that_matched() {
        let mut b = Book::default();
        let o = Order {
            limit: Some(100.into()),
            ..order(SWAP, true)
        };
        b.place(o, 105.into()).unwrap();
        b.history[0].time = 125;
        b.mark(SWAP, 98.into()).unwrap();
        b.history[1].time = 181;
        let chart = Overlay::local(&b, SWAP, Some(D::ONE));
        let rows = chart.executions(&bars(), 0);
        assert_eq!(rows[0], Executions::default());
        assert_eq!(rows[1].buy, Some(98.into()));
        assert_eq!(chart.levels[0].value, 98.);
    }

    #[test]
    fn remote_levels_ignore_missing_prices_empty_cash_and_other_products() {
        let mut a = Account::default();
        a.positions.push(Item {
            market: SWAP.into(),
            position: Some(PositionData {
                quantity: D::ONE,
                entry: Some(200.into()),
                liquidation: Some(250.into()),
                pnl: Some((-2).into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        a.coins.insert(
            "BTC".into(),
            CurrencyBalance {
                cash: Some(D::ONE),
                cost: Some(104.into()),
                ..Default::default()
            },
        );
        let levels = Overlay::connected(&a, SWAP, true).levels;
        assert_eq!(levels.len(), 2);
        assert_eq!(levels[0].color, Tone::Loss);
        assert_eq!(levels[1].value, 250.);
        assert_eq!(levels[1].color, Tone::Liquidation);
        a.coins.insert(
            "USDT".into(),
            CurrencyBalance {
                usd: Some(104.into()),
                equity: Some(100.into()),
                ..Default::default()
            },
        );
        assert_eq!(Overlay::connected(&a, SPOT, false).levels[0].value, 104.);
        assert_eq!(Overlay::connected(&a, SPOT, true).levels[0].value, 100.);
        a.coins.get_mut("BTC").unwrap().cash = Some(D::ZERO);
        a.positions[0].position.as_mut().unwrap().liquidation = Some(D::ZERO);
        assert!(Overlay::connected(&a, SPOT, true).levels.is_empty());
        assert_eq!(Overlay::connected(&a, SWAP, true).levels.len(), 1);
    }
}
