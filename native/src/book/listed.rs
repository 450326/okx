//! Isolated paper lots, kept outside the spot/swap order router.
use super::{fmt, Book, Record, D};
use crate::derivatives::{valid_price, Product, Quote};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Holding {
    pub id: u64,
    pub quote: Quote,
    pub entry: D,
    pub entry_fx: D,
    pub qty: u32,
    pub long: bool,
    pub leverage: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Open { long: bool, leverage: u32 },
    Reduce(u64),
    Settle(u64, D),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Trade {
    pub quote: Quote,
    pub qty: u32,
    pub action: Action,
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Cost {
    pub label: &'static str,
    pub price: D,
    pub reserve: D,
    pub fee: D,
    pub pnl: D,
}
const INVALID: &str = "模拟合约持仓无效";
const CHANGED: &str = "持仓或行情已变化，请重新确认";
fn lots(qty: u32) -> Result<()> {
    ensure!(
        (1..=100_000).contains(&qty),
        "请输入 1 至 100000 的整张数量"
    );
    Ok(())
}
fn side(q: &Quote, long: bool, lev: u32) -> Result<()> {
    ensure!(
        match q.product {
            Product::Future => matches!(lev, 1 | 5 | 10 | 20 | 50),
            _ => long && lev == 1,
        },
        "期权仅允许全额买入或卖出持仓"
    );
    Ok(())
}
fn money(v: D) -> D {
    v.round_dp(12).normalize()
}
fn fee(notional: D) -> D {
    money(notional * D::new(5, 4))
}
impl Holding {
    pub fn validate(&self) -> Result<()> {
        self.quote.validate()?;
        lots(self.qty)?;
        side(&self.quote, self.long, self.leverage)?;
        let mut entry = self.quote.clone();
        entry.fx = self.entry_fx;
        entry.price = self.entry;
        entry.validate()?;
        ensure!(self.id > 0 && self.reserve() > D::ZERO, INVALID);
        Ok(())
    }
    pub fn reserve(&self) -> D {
        self.entry * self.quote.face * D::from(self.qty) / self.entry_fx / D::from(self.leverage)
    }
    fn profit(&self, price: D, qty: u32) -> D {
        let units = self.quote.face * D::from(qty);
        let locked = self.reserve() * D::from(qty) / D::from(self.qty);
        let delta = if self.quote.product == Product::Future {
            (if self.long {
                price - self.entry
            } else {
                self.entry - price
            }) * units
                / self.quote.fx
        } else {
            price * units / self.quote.fx - locked
        };
        money(delta).max(-locked)
    }
    pub fn pnl(&self) -> D {
        self.profit(self.quote.price, self.qty)
    }
    fn liquidated(&self) -> bool {
        self.quote.product == Product::Future
            && self.reserve() + self.pnl()
                <= self.quote.price * self.quote.face * D::from(self.qty) * D::new(5, 3)
                    / self.quote.fx
    }
    pub fn side(&self) -> &'static str {
        match self.quote.product {
            Product::Future if self.long => "多",
            Product::Future => "空",
            p => p.title(),
        }
    }
}
impl Book {
    pub(crate) fn listed_reserve(&self) -> D {
        self.listed.iter().map(Holding::reserve).sum()
    }
    pub(crate) fn check_listed(&self) -> Result<()> {
        let mut ids: std::collections::HashSet<_> = self
            .positions
            .iter()
            .map(|p| p.order.id)
            .chain(self.pending.iter().map(|o| o.id))
            .collect();
        for h in &self.listed {
            h.validate()?;
            ensure!(h.id <= self.sequence && ids.insert(h.id), INVALID);
        }
        Ok(())
    }
    pub(crate) fn listed_cost(&self, t: &Trade, now: i64) -> Result<Cost> {
        let q = &t.quote;
        lots(t.qty)?;
        q.validate()?;
        let units = q.face * D::from(t.qty);
        let px = q.price;
        match t.action {
            Action::Open { long, leverage } => {
                q.current(now)?;
                side(q, long, leverage)?;
                ensure!(
                    self.listed.len() + self.positions.len() + self.pending.len() < 200,
                    "持仓或委托数量已达上限"
                );
                ensure!(
                    self.listed
                        .iter()
                        .filter(|p| p.quote.key() == q.key())
                        .all(|p| p.quote == *q),
                    CHANGED
                );
                let value = px * units / q.fx;
                let reserve = value / D::from(leverage);
                ensure!(
                    reserve >= D::new(1, 8) && reserve <= D::from(1_000_000_000),
                    "金额超出范围"
                );
                let label = match q.product {
                    Product::Future if long => "开多",
                    Product::Future => "开空",
                    Product::Call => "买入看涨",
                    Product::Put => "买入看跌",
                };
                Ok(Cost {
                    label,
                    price: px,
                    reserve,
                    fee: fee(value),
                    pnl: D::ZERO,
                })
            }
            Action::Reduce(id) | Action::Settle(id, _) => {
                let h = self.listed.iter().find(|p| p.id == id).context(CHANGED)?;
                ensure!(h.quote == *q && t.qty <= h.qty, CHANGED);
                let (label, price) = if let Action::Settle(_, underlying) = t.action {
                    ensure!(
                        now >= q.expiry && t.qty == h.qty && valid_price(underlying),
                        "仅到期后可按标的结算价全部结算"
                    );
                    (
                        "到期模拟结算",
                        match q.product {
                            Product::Future => underlying,
                            Product::Call => (underlying - q.strike).max(D::ZERO),
                            Product::Put => (q.strike - underlying).max(D::ZERO),
                        },
                    )
                } else {
                    q.current(now)?;
                    (
                        if q.product != Product::Future {
                            "卖出平仓"
                        } else if h.long {
                            "平多"
                        } else {
                            "平空"
                        },
                        px,
                    )
                };
                let reserve = h.reserve() * D::from(t.qty) / D::from(h.qty);
                let pnl = h.profit(price, t.qty);
                let fee = fee(price * units / q.fx).min((reserve + pnl).max(D::ZERO));
                Ok(Cost {
                    label,
                    price,
                    reserve,
                    fee,
                    pnl,
                })
            }
        }
    }
    pub(crate) fn execute_listed(&mut self, t: &Trade, now: i64) -> Result<()> {
        let cost = self.listed_cost(t, now)?;
        self.apply_listed(t, cost, now)
    }
    fn apply_listed(&mut self, t: &Trade, c: Cost, now: i64) -> Result<()> {
        let next = self.sequence.checked_add(1).context(INVALID)?;
        let delta = c.pnl - c.fee;
        let q = &t.quote;
        let detail = match t.action {
            Action::Open { long, leverage } => {
                ensure!(self.free() >= c.reserve + c.fee, "可用余额不足");
                self.listed.push(Holding {
                    id: next,
                    quote: q.clone(),
                    qty: t.qty,
                    long,
                    leverage,
                    entry: c.price,
                    entry_fx: q.fx,
                });
                format!("{leverage}× · 占用 {} USDT", fmt(c.reserve, 8))
            }
            Action::Reduce(id) | Action::Settle(id, _) => {
                let pos = self
                    .listed
                    .iter()
                    .position(|h| h.id == id)
                    .context(CHANGED)?;
                let h = &mut self.listed[pos];
                let settle = match t.action {
                    Action::Settle(_, px) => format!(" · 自动结算标的价 {px}"),
                    _ => String::new(),
                };
                let note = format!(
                    "持仓 #{id} · {} {}× · 开仓价 {}{settle} · 盈亏 {} USDT",
                    h.side(),
                    h.leverage,
                    h.entry,
                    fmt(c.pnl, 8)
                );
                h.qty -= t.qty;
                if h.qty == 0 {
                    self.listed.remove(pos);
                }
                note
            }
        };
        self.sequence = next;
        self.balance += delta;
        self.fees += c.fee;
        self.realized += c.pnl;
        self.history.push(Record {
            time: now,
            id: next,
            market: q.key(),
            note: format!(
                "{} · {} 张 × {} · {} {} · {} · 手续费 {} USDT · 汇率 {} · 行情 {}",
                c.label,
                t.qty,
                q.face,
                c.price,
                q.venue.unit(),
                detail,
                fmt(c.fee, 8),
                q.fx,
                crate::derivatives::clock(q.at)
            ),
            change: delta,
            balance: self.balance,
            receipt: None,
        });
        Ok(())
    }
    // Refresh only identical contracts. No rolling of a position into the next month.
    pub(crate) fn mark_listed(&mut self, quotes: &[Quote], now: i64) -> Result<bool> {
        let by_key: std::collections::HashMap<_, _> = quotes.iter().map(|q| (q.key(), q)).collect();
        let mut changed = false;
        let mut liquidate = Vec::new();
        for h in &mut self.listed {
            let Some(&q) = by_key.get(&h.quote.key()) else {
                continue;
            };
            if !q.same_spec(&h.quote)
                || q.at < h.quote.at
                || *q == h.quote
                || q.current(now).is_err()
            {
                continue;
            }
            h.quote = q.clone();
            changed = true;
            if h.liquidated() {
                liquidate.push(Trade {
                    quote: q.clone(),
                    qty: h.qty,
                    action: Action::Reduce(h.id),
                })
            }
        }
        for t in liquidate {
            let mut c = self.listed_cost(&t, now)?;
            c.label = "逐仓强平";
            self.apply_listed(&t, c, now)?;
        }
        Ok(changed)
    }
}
