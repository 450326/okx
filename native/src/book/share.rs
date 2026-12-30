//! Local exact-input swaps only. A quote key is never a mint or exchange instrument.
use super::{Book, Kind, Order, Position, Receipt, D};
use crate::{chain::swap, market::ashare};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

const CASH_DP: u32 = 6;
const TOKEN_DP: u32 = 8;
const RANGE: &str = "数量或价格超出范围";
const SMALL: &str = "兑换数量过小";

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize, Default)]
pub(crate) enum Cash {
    #[default]
    Usdc,
    Usdt,
}
impl Cash {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Usdc => "USDC",
            Self::Usdt => "USDT",
        }
    }
}

pub(crate) fn is_stock(key: &str) -> bool {
    matches!(key.strip_prefix("5:").and_then(ashare::group), Some(2..=4))
}
// The raw 5: key is reserved for fully funded paper tokens. A derived key
// keeps the two positions and their lifecycle independent even on one stock.
pub(crate) fn contract(key: &str) -> String {
    format!("{key}:perp")
}
pub(crate) fn underlying(key: &str) -> Option<&str> {
    key.strip_suffix(":perp").filter(|k| is_stock(k))
}
pub(crate) fn quote_key(key: &str) -> Option<&str> {
    underlying(key).or_else(|| is_stock(key).then_some(key))
}
pub(crate) fn valid_contract(o: &Order) -> bool {
    underlying(&o.market).is_some()
        && o.kind == Kind::Swap
        && o.qty.fract().is_zero()
        && o.valid_leverage()
        && [Some(o.qty), o.limit, o.tp, o.sl]
            .into_iter()
            .flatten()
            .all(|v| v > D::ZERO && v <= D::from(1_000_000_000u64) && v.normalize().scale() <= 12)
}
pub(crate) fn token(key: &str) -> String {
    format!("{}x", key.trim_start_matches("5:").to_ascii_uppercase())
}
pub(crate) fn valid_order(o: &Order) -> bool {
    is_stock(&o.market)
        && o.kind == Kind::Spot
        && o.long
        && o.valid_leverage()
        && !o.cross
        && o.limit.is_none()
        && o.tp.is_none()
        && o.sl.is_none()
        && o.qty > D::ZERO
        && o.qty <= D::from(1_000_000_000u64)
        && o.qty.normalize().scale() <= TOKEN_DP
}
pub(crate) fn price(cny: D, rate: D) -> Result<D> {
    ensure!(rate >= D::ONE && rate <= D::from(100), "汇率不可用");
    let price = cny
        .checked_div(rate)
        .context(RANGE)?
        .round_dp(12)
        .normalize();
    super::number(&price.to_string())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Exchange {
    pub cash: Cash,
    pub sell: bool,
    pub pay: D,
    pub receive: D,
    pub minimum: D,
    pub cny: D,
    pub rate: D,
}

impl Exchange {
    pub fn input(&self, key: &str) -> String {
        if self.sell {
            token(key)
        } else {
            self.cash.symbol().into()
        }
    }
    pub fn output(&self, key: &str) -> String {
        if self.sell {
            self.cash.symbol().into()
        } else {
            token(key)
        }
    }
    pub fn price(&self) -> Result<D> {
        price(self.cny, self.rate)
    }
    pub fn fee(&self) -> Result<D> {
        let gross = if self.sell {
            self.pay
                .checked_mul(self.price()?)
                .context(RANGE)?
                .trunc_with_scale(CASH_DP)
        } else {
            self.pay
        };
        let spot = Order {
            kind: Kind::Spot,
            ..Default::default()
        };
        Ok((gross * spot.fee_rate(false)).round_dp(CASH_DP).normalize())
    }
}

impl Book {
    pub(crate) fn share_available(&self, key: &str, sell: bool) -> D {
        if sell {
            self.positions
                .iter()
                .find(|p| p.order.market == key && valid_order(&p.order))
                .map_or(D::ZERO, |p| p.order.qty)
        } else {
            // A single paper balance funds both stablecoin denominations at par.
            self.free().trunc_with_scale(CASH_DP)
        }
        .normalize()
    }

    pub(crate) fn quote_share(
        &self,
        key: &str,
        sell: bool,
        cash: Cash,
        text: &str,
        cny: D,
        rate: D,
    ) -> Result<Exchange> {
        ensure!(is_stock(key), "指数仅支持查看行情");
        let digits = if sell { TOKEN_DP } else { CASH_DP };
        let pay = D::from_i128_with_scale(swap::units(text, digits)? as i128, digits).normalize();
        super::number(&pay.to_string())?;
        let available = self.share_available(key, sell);
        let mut q = Exchange {
            cash,
            sell,
            pay,
            cny,
            rate,
            receive: D::ZERO,
            minimum: D::ZERO,
        };
        ensure!(
            pay <= available,
            "可用余额不足 · 还差 {} {}",
            (pay - available).normalize(),
            q.input(key)
        );
        let px = q.price()?;
        let fee = q.fee()?;
        let precision = if sell { CASH_DP } else { TOKEN_DP };
        q.receive = if sell {
            pay.checked_mul(px)
                .context(RANGE)?
                .trunc_with_scale(CASH_DP)
                - fee
        } else {
            (pay - fee)
                .checked_div(px)
                .context(RANGE)?
                .trunc_with_scale(TOKEN_DP)
        }
        .normalize();
        // Match the chain quote's exact-input threshold in atomic output units.
        q.minimum = (q.receive * D::new(10_000 - swap::SLIPPAGE as i64, 4))
            .trunc_with_scale(precision)
            .normalize();
        ensure!(q.minimum > D::ZERO, SMALL);
        if !sell {
            ensure!(
                self.share_available(key, true) + q.receive <= D::from(1_000_000_000u64),
                RANGE
            );
            ensure!(
                self.positions.len() + self.pending.len() + self.listed.len() < 200
                    || self.share_available(key, true) > D::ZERO,
                "本地持仓和挂单总数已达上限"
            );
        }
        Ok(q)
    }

    // Reprice at confirmation. The input is fixed and the output must meet the
    // user's original minimum. Only the candidate ledger is mutated.
    pub(crate) fn swap_share(
        &mut self,
        key: &str,
        quote: &Exchange,
        cny: D,
        rate: D,
    ) -> Result<Exchange> {
        let mut fill = self.quote_share(
            key,
            quote.sell,
            quote.cash,
            &quote.pay.to_string(),
            cny,
            rate,
        )?;
        ensure!(
            fill.receive >= quote.minimum,
            "低于最低到账数量，请重新报价"
        );
        fill.minimum = quote.minimum;
        let fee = fill.fee()?;
        let px = fill.price()?;
        let qty = if fill.sell { fill.pay } else { fill.receive };
        let order = Order {
            id: self.sequence.checked_add(1).context(RANGE)?,
            market: key.into(),
            kind: Kind::Spot,
            qty,
            long: true,
            leverage: 1,
            ..Default::default()
        };
        ensure!(valid_order(&order), RANGE);
        let existing = self.positions.iter().position(|p| p.order.market == key);
        if let Some(i) = existing {
            ensure!(valid_order(&self.positions[i].order), "持仓校验失败");
        }
        let (entry, margin, delta) = if fill.sell {
            let i = existing.context("持仓已变更")?;
            let p = &mut self.positions[i];
            let entry = p.entry;
            let released = if qty == p.order.qty {
                self.positions.remove(i).margin
            } else {
                // Leave the last fraction of cost with the remaining tokens.
                let released = (p.margin * qty / p.order.qty).trunc_with_scale(8);
                p.margin -= released;
                p.order.qty -= qty;
                p.mark = px;
                released
            };
            let net = fill.receive - released;
            self.realized += net + fee;
            (Some(entry), released, net)
        } else {
            let cost = fill.pay - fee;
            if let Some(i) = existing {
                let p = &mut self.positions[i];
                p.order.qty += qty;
                p.margin += cost;
                p.entry = (p.margin / p.order.qty).round_dp(12);
                p.mark = px;
            } else {
                self.positions.push(Position {
                    order: order.clone(),
                    entry: (cost / qty).round_dp(12),
                    mark: px,
                    margin: cost,
                });
            }
            (None, cost, -fee)
        };
        self.sequence = order.id;
        self.fees += fee;
        self.record_event(
            Receipt {
                exchange: Some(fill.clone()),
                order,
                price: Some(px),
                entry,
                margin,
                fee,
            },
            format!(
                "{} {} → {} {}",
                fill.pay,
                fill.input(key),
                fill.receive,
                fill.output(key)
            ),
            delta,
        );
        Ok(fill)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SH: &str = "5:sh600519";
    #[test]
    fn exact_input_in_both_currencies_preserves_one_cash_balance() {
        for cash in [Cash::Usdc, Cash::Usdt] {
            let mut b = Book::default();
            let start = b.free();
            let (cny, rate) = (D::from(70), D::from(7));
            let buy = b.quote_share(SH, false, cash, "100", cny, rate).unwrap();
            assert_eq!(buy.receive, D::new(9995, 3));
            assert_eq!(buy.minimum, D::new(9945025, 6));
            assert_eq!(buy.fee().unwrap(), D::new(5, 2));
            b.swap_share(SH, &buy, cny, rate).unwrap();
            assert_eq!(b.free(), start - D::from(100));
            assert_eq!(b.share_available(SH, true), buy.receive);
            assert_eq!(b.equity(), start - buy.fee().unwrap());
            let other = if cash == Cash::Usdc {
                Cash::Usdt
            } else {
                Cash::Usdc
            };
            let partial = b.quote_share(SH, true, other, "4", cny, rate).unwrap();
            b.swap_share(SH, &partial, cny, rate).unwrap();
            assert_eq!(b.free(), start - D::from(100) + partial.receive);
            assert_eq!(b.share_available(SH, true), D::new(5995, 3));
            assert!(b.swap_share(SH, &buy, D::from(71), rate).is_err());
            assert!(b.quote_share(SH, true, other, "6", cny, rate).is_err());
            let rest = b.quote_share(SH, true, other, "5.995", cny, rate).unwrap();
            b.swap_share(SH, &rest, cny, rate).unwrap();
            assert!(b.positions.is_empty());
            assert_eq!(
                b.free(),
                start - D::from(100) + partial.receive + rest.receive
            );
            assert_eq!(b.free() + b.fees, start);
            assert_eq!(b.history.len(), 3);
            assert_eq!(b.sequence, 3);
            assert!(b.swap_share(SH, &rest, cny, rate).is_err());
        }
    }
    #[test]
    fn full_balance_averaging_and_repricing_never_spend_more_than_the_input() {
        let mut b = Book::default();
        let (cny, rate) = (D::from(1528), D::new(66916, 4));
        let start = b.free();
        for sum in ["1.234567", "9998.765433"] {
            let buy = b
                .quote_share(SH, false, Cash::Usdt, sum, cny, rate)
                .unwrap();
            let f = b.swap_share(SH, &buy, D::from(1529), rate).unwrap();
            assert!(f.receive < buy.receive && f.receive >= buy.minimum);
        }
        assert_eq!(b.positions.len(), 1);
        assert_eq!(b.free(), D::ZERO);
        assert_eq!(b.fees + b.used(), start);
        assert!(b
            .quote_share(SH, false, Cash::Usdc, "1", cny, rate)
            .is_err());
        assert!(b.close(b.positions[0].order.id, None, cny, "raw").is_err());
        let back = b
            .quote_share(
                SH,
                true,
                Cash::Usdc,
                &b.share_available(SH, true).to_string(),
                cny,
                rate,
            )
            .unwrap();
        let frozen = serde_json::to_vec(&b).unwrap();
        assert!(b.swap_share(SH, &back, D::from(1500), rate).is_err());
        assert_eq!(serde_json::to_vec(&b).unwrap(), frozen);
        b.swap_share(SH, &back, cny, rate).unwrap();
        assert_eq!(b.free(), back.receive);
        assert!(b.free() < start);
    }
    #[test]
    fn partial_sale_keeps_the_cost_of_a_fractional_remainder() {
        let mut b = Book::default();
        let (cny, rate) = (D::ONE, D::from(10));
        let buy = b
            .quote_share(SH, false, Cash::Usdt, "1", cny, rate)
            .unwrap();
        b.swap_share(SH, &buy, cny, rate).unwrap();
        let part = b
            .quote_share(SH, true, Cash::Usdc, "9.99499999", cny, rate)
            .unwrap();
        b.swap_share(SH, &part, cny, rate).unwrap();
        assert_eq!(b.share_available(SH, true), D::new(1, 8));
        assert!(b.positions[0].margin > D::ZERO);
        crate::store::Store::check_book(&b).unwrap();
        b.swap_share(SH, &buy, cny, rate).unwrap();
        let remaining = b.share_available(SH, true).to_string();
        let rest = b
            .quote_share(SH, true, Cash::Usdt, &remaining, cny, rate)
            .unwrap();
        b.swap_share(SH, &rest, cny, rate).unwrap();
        assert!(b.positions.is_empty());
        assert_eq!(
            b.free(),
            Book::default().free() - D::from(2) + part.receive + rest.receive
        );
    }
    #[test]
    fn symbols_precision_and_forbidden_routes() {
        let b = Book::default();
        let q = |k, t| b.quote_share(k, false, Cash::Usdc, t, D::from(70), D::from(7));
        for k in [
            "5:sh000001",
            "5:sz399006",
            "5:sz600519",
            "0:sh600519",
            "5:sh600519x",
            "5:bj",
        ] {
            assert!(q(k, "2").is_err());
        }
        for k in ["5:sh600519", "5:sz000001", "5:bj920047"] {
            assert!(q(k, "2").is_ok());
        }
        for t in ["", "0", "-1", "nan", "10001", "0.1234567", "1e3"] {
            assert!(q(SH, t).is_err());
        }
        assert!(price(D::ONE, D::ZERO).is_err());
        assert!(price(D::ZERO, D::from(7)).is_err());
        assert_eq!(token(SH), "SH600519x");
    }
}
