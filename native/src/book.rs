//! Local paper ledger. No exchange credentials or network calls in this module.
mod capital;
pub mod listed;
pub(crate) mod share;
use anyhow::{bail, ensure, Result};
use rust_decimal::Decimal as D;
use serde::{Deserialize, Serialize};

pub fn number(text: &str) -> Result<D> {
    let n = D::from_str_exact(text.trim()).map_err(|_| anyhow::anyhow!("请输入有效数字"))?;
    ensure!(
        n > D::ZERO && n <= D::from(1_000_000_000u64) && n.scale() <= 12,
        "数量或价格超出范围"
    );
    Ok(n)
}
pub fn fmt(n: D, digits: u32) -> String {
    n.round_dp(digits).normalize().to_string()
}
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum Kind {
    #[default]
    Swap,
    Spot,
    Event,
}

#[derive(Clone, Default, Serialize, Deserialize, Debug)]
pub struct Order {
    pub id: u64,
    pub market: String,
    pub kind: Kind,
    pub long: bool,
    pub qty: D,
    pub limit: Option<D>,
    pub leverage: u32,
    #[serde(default)]
    pub high_leverage: bool,
    pub cross: bool,
    pub tp: Option<D>,
    pub sl: Option<D>,
}

impl Order {
    pub fn valid_leverage(&self) -> bool {
        if self.kind != Kind::Swap {
            return self.leverage == 1 && !self.high_leverage;
        }
        match self.leverage {
            1..=50 => !self.high_leverage,
            100 | 500 | 1000 | 2000 => self.high_leverage,
            _ => false,
        }
    }
    pub(crate) fn fee_rate(&self, maker: bool) -> D {
        if self.kind == Kind::Event {
            D::ZERO
        } else {
            D::new(if maker { 2 } else { 5 }, 4)
        }
    }
    pub fn margin(&self, price: D) -> D {
        (self.qty * price / D::from(self.leverage.max(1))).round_dp(8)
    }
    pub fn fee(&self, price: D, maker: bool) -> D {
        (self.qty * price * self.fee_rate(maker)).round_dp(8)
    }
    pub fn validate(&self, price: D) -> Result<()> {
        ensure!(!self.market.starts_with("D:"), "期货期权仅支持专用模拟账本");
        ensure!(
            !self.market.starts_with("5:") || share::valid_contract(self),
            crate::market::READ_ONLY
        );
        number(&self.qty.to_string())?;
        number(&price.to_string())?;
        ensure!(
            self.valid_leverage(),
            "常规杠杆 1–50×，危险⚠️杠杠仅限模拟盘，可选 100 / 500 / 1000 / 2000×"
        );
        ensure!(
            self.kind == Kind::Swap || (self.long && self.leverage == 1 && !self.cross),
            "现货及预测仅支持全额买入"
        );
        if self.kind == Kind::Event {
            ensure!(price <= D::ONE, "概率须在 0 至 1 之间");
        }
        ensure!(self.margin(price) > D::ZERO, "订单金额过小");
        if let Some(tp) = self.tp {
            ensure!(
                tp > D::ZERO && if self.long { tp > price } else { tp < price },
                "止盈方向错误"
            );
        }
        if let Some(sl) = self.sl {
            ensure!(
                sl > D::ZERO && if self.long { sl < price } else { sl > price },
                "止损方向错误"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Position {
    pub order: Order,
    pub entry: D,
    pub mark: D,
    pub margin: D,
}
impl Position {
    pub fn pnl(&self) -> D {
        let change = if self.order.long {
            self.mark - self.entry
        } else {
            self.entry - self.mark
        };
        (change * self.order.qty).round_dp(8)
    }
    fn maintenance(&self) -> D {
        self.maintenance_for(self.mark * self.order.qty)
    }
    fn maintenance_for(&self, notional: D) -> D {
        // Paper-only high tiers use half of initial margin as maintenance.
        // A flat 0.5% would liquidate 500–2000x at an unchanged price.
        if self.order.high_leverage {
            notional / (D::from(self.order.leverage) * D::from(2))
        } else {
            notional * D::new(5, 3)
        }
    }
    // Display only. Solve margin + PnL = maintenance at the candidate price.
    // Cross liquidation depends on the whole account, not a fixed position price.
    pub(crate) fn isolated_liquidation(&self) -> Option<D> {
        let o = &self.order;
        if o.kind != Kind::Swap || o.cross || !o.valid_leverage() || o.qty <= D::ZERO {
            return None;
        }
        let rate = self.maintenance_for(D::ONE);
        let per_unit = self.margin.checked_div(o.qty)?;
        let price = if o.long {
            self.entry
                .checked_sub(per_unit)?
                .checked_div(D::ONE - rate)?
        } else {
            self.entry
                .checked_add(per_unit)?
                .checked_div(D::ONE + rate)?
        };
        (price > D::ZERO).then_some(price)
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Receipt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) exchange: Option<share::Exchange>,
    pub order: Order,
    pub price: Option<D>,
    pub entry: Option<D>,
    pub fee: D,
    pub margin: D,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Record {
    pub time: i64,
    pub id: u64,
    pub market: String,
    pub note: String,
    pub change: D,
    pub balance: D,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<Receipt>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Book {
    pub balance: D,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_balance: Option<D>,
    // A separate paper funding pocket. It cannot collateralize orders or positions.
    #[serde(default, skip_serializing_if = "D::is_zero")]
    pub funding: D,
    pub fees: D,
    pub realized: D,
    pub positions: Vec<Position>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listed: Vec<listed::Holding>,
    pub pending: Vec<Order>,
    pub history: Vec<Record>,
    #[serde(default)]
    pub equity_samples: Vec<(i64, D)>,
    pub sequence: u64,
}
impl Default for Book {
    fn default() -> Self {
        Self {
            balance: D::from(10_000),
            reset_balance: None,
            funding: D::ZERO,
            fees: D::ZERO,
            realized: D::ZERO,
            positions: vec![],
            listed: vec![],
            pending: vec![],
            history: vec![],
            equity_samples: vec![],
            sequence: 0,
        }
    }
}
impl Book {
    pub(crate) fn transfer(&mut self, amount: D, into_trading: bool) -> Result<()> {
        number(&amount.to_string())?;
        ensure!(amount.scale() <= 8, "划转金额最多八位小数");
        let available = if into_trading {
            self.funding
        } else {
            self.free()
        };
        ensure!(amount <= available, "可划转余额不足");
        let change = if into_trading { amount } else { -amount };
        let next = self
            .balance
            .checked_add(change)
            .ok_or_else(|| anyhow::anyhow!("金额超出范围"))?;
        let funding = self
            .funding
            .checked_sub(change)
            .ok_or_else(|| anyhow::anyhow!("金额超出范围"))?;
        ensure!(
            funding >= D::ZERO && next - self.balance == change && self.funding - funding == change,
            "金额精度无效"
        );
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("账本超出限制"))?;
        self.funding = funding;
        self.balance = next;
        self.history.push(Record {
            time: now(),
            id: self.sequence,
            market: "USDT".into(),
            note: if into_trading {
                "资金账户 → 交易账户"
            } else {
                "交易账户 → 资金账户"
            }
            .into(),
            change,
            balance: self.balance,
            receipt: None,
        });
        Ok(())
    }
    pub fn frozen(&self) -> D {
        self.pending
            .iter()
            .map(|o| {
                let p = o.limit.unwrap();
                o.margin(p) + o.fee(p, false)
            })
            .sum()
    }
    pub fn used(&self) -> D {
        self.positions.iter().map(|p| p.margin).sum::<D>() + self.listed_reserve()
    }
    pub fn pnl(&self) -> D {
        self.positions.iter().map(Position::pnl).sum::<D>()
            + self.listed.iter().map(listed::Holding::pnl).sum::<D>()
    }
    fn committed(&self) -> D {
        let loss: D = self
            .positions
            .iter()
            .filter(|p| p.order.cross)
            .map(|p| p.pnl().min(D::ZERO))
            .sum();
        self.frozen() + self.used() - loss
    }
    pub fn free(&self) -> D {
        (self.balance - self.committed()).max(D::ZERO)
    }
    pub fn equity(&self) -> D {
        self.balance + self.pnl()
    }
    // Samples belong to the book so snapshots and resets keep the same timeline.
    // Keep recent observations at a higher resolution and compact older periods.
    pub fn sample_equity(&mut self, at: i64) {
        let value = self.equity();
        let points = &mut self.equity_samples;
        if let Some(last) = points.last_mut() {
            if last.0 > at {
                return;
            }
            if last.0 == at {
                last.1 = value;
                return;
            }
        }
        points.push((at, value));
        let mut slot = None;
        points.retain(|(ts, _)| {
            let age = at.saturating_sub(*ts);
            let step = match age {
                0..=86400 => 300,
                86401..=604800 => 1800,
                604801..=2592000 => 7200,
                _ => 86400,
            };
            let k = (step, ts / step);
            if age > 365 * 86400 || (slot == Some(k) && *ts != at) {
                return false;
            }
            slot = Some(k);
            true
        });
    }
    fn record(&mut self, o: &Order, note: String, delta: D) {
        self.record_event(
            Receipt {
                exchange: None,
                order: o.clone(),
                price: None,
                entry: None,
                fee: D::ZERO,
                margin: D::ZERO,
            },
            note,
            delta,
        );
    }
    fn record_event(&mut self, receipt: Receipt, note: String, delta: D) {
        let o = &receipt.order;
        self.balance += delta;
        self.history.push(Record {
            time: now(),
            id: o.id,
            market: o.market.clone(),
            note,
            change: delta,
            balance: self.balance,
            receipt: Some(receipt),
        });
    }
    // Called on a candidate copy; only commit after the SQLite write succeeds.
    pub fn place(&mut self, mut order: Order, mark: D) -> Result<()> {
        number(&mark.to_string())?;
        let price = order.limit.unwrap_or(mark);
        order.validate(price)?;
        ensure!(
            self.positions.len() + self.pending.len() + self.listed.len() < 200,
            "本地持仓和挂单总数已达上限"
        );
        self.compatible(&order)?;
        order.id = self.sequence + 1;
        ensure!(
            self.free() >= order.margin(price) + order.fee(price, false),
            "可用余额不足"
        );
        let rests = order.limit.is_some()
            && if order.long {
                price < mark
            } else {
                price > mark
            };
        if rests {
            self.record(
                &order,
                format!("限价挂单 · {} @ {}", order.qty, price),
                D::ZERO,
            );
            self.pending.push(order);
        } else {
            self.fill(&order, mark, false)?;
        }
        self.sequence += 1;
        Ok(())
    }
    fn compatible(&self, o: &Order) -> Result<()> {
        for other in self
            .positions
            .iter()
            .map(|p| &p.order)
            .chain(self.pending.iter())
            .filter(|p| p.market == o.market)
        {
            ensure!(
                other.long == o.long
                    && other.cross == o.cross
                    && other.leverage == o.leverage
                    && other.kind == o.kind,
                "单向持仓，请先平仓并撤销不匹配的挂单"
            );
        }
        Ok(())
    }
    fn fill(&mut self, o: &Order, price: D, maker: bool) -> Result<()> {
        o.validate(price)?;
        self.compatible(o)?;
        let fee = o.fee(price, maker);
        let margin = o.margin(price);
        ensure!(self.free() >= margin + fee, "余额不足，无法成交");
        if let Some(p) = self
            .positions
            .iter_mut()
            .find(|p| p.order.market == o.market)
        {
            let qty = p.order.qty + o.qty;
            if share::underlying(&o.market).is_some() {
                number(&qty.normalize().to_string())?;
            }
            p.entry = ((p.entry * p.order.qty + price * o.qty) / qty).round_dp(12);
            p.order.qty = qty;
            p.mark = price;
            p.margin += margin;
            p.order.tp = o.tp.or(p.order.tp);
            p.order.sl = o.sl.or(p.order.sl);
        } else {
            self.positions.push(Position {
                order: o.clone(),
                entry: price,
                mark: price,
                margin,
            });
        }
        self.fees += fee;
        self.record_event(
            Receipt {
                exchange: None,
                order: o.clone(),
                price: Some(price),
                entry: None,
                fee,
                margin,
            },
            format!(
                "{} {} @ {}",
                if o.long { "买入" } else { "开空" },
                o.qty,
                price
            ),
            -fee,
        );
        Ok(())
    }
    pub fn cancel(&mut self, id: u64) -> Result<()> {
        let i = self
            .pending
            .iter()
            .position(|o| o.id == id)
            .ok_or_else(|| anyhow::anyhow!("委托已变更"))?;
        let o = self.pending.remove(i);
        self.record(&o, "已撤销".into(), D::ZERO);
        Ok(())
    }
    pub(crate) fn change_stops(
        &mut self,
        id: u64,
        price: D,
        tp: Option<D>,
        sl: Option<D>,
    ) -> Result<()> {
        let pos = self
            .positions
            .iter_mut()
            .find(|p| p.order.id == id)
            .ok_or_else(|| anyhow::anyhow!("持仓已关闭"))?;
        ensure!(pos.order.kind == Kind::Swap, "仅支持合约");
        let mut order = pos.order.clone();
        order.tp = tp;
        order.sl = sl;
        order.validate(price)?;
        pos.order = order;
        Ok(())
    }
    pub fn add_margin(&mut self, id: u64, amount: D) -> Result<()> {
        ensure!(
            amount > D::ZERO && amount <= self.free(),
            "保证金金额超出可用范围"
        );
        let Some(p) = self.positions.iter_mut().find(|p| p.order.id == id) else {
            bail!("持仓已变更")
        };
        ensure!(
            p.order.kind == Kind::Swap && !p.order.cross,
            "仅逐仓合约支持追加"
        );
        p.margin += amount;
        let o = p.order.clone();
        self.record(&o, format!("追加保证金 {}", amount), D::ZERO);
        Ok(())
    }
    pub fn close(&mut self, id: u64, qty: Option<D>, price: D, reason: &str) -> Result<()> {
        let i = self
            .positions
            .iter()
            .position(|p| p.order.id == id)
            .ok_or_else(|| anyhow::anyhow!("持仓已变更"))?;
        let mut p = self.positions[i].clone();
        ensure!(
            !p.order.market.starts_with("5:") || share::valid_contract(&p.order),
            "请通过 A 股模拟兑换卖出"
        );
        let size = qty.unwrap_or(p.order.qty);
        ensure!(
            share::underlying(&p.order.market).is_none() || size.fract().is_zero(),
            "合约数量须为整张"
        );
        ensure!(
            size > D::ZERO && size <= p.order.qty && price > D::ZERO,
            "平仓数量或价格无效"
        );
        let released = if size == p.order.qty {
            p.margin
        } else {
            (p.margin * size / p.order.qty).round_dp(8)
        };
        if size < p.order.qty && share::underlying(&p.order.market).is_some() {
            ensure!(
                released > D::ZERO && released < p.margin,
                "剩余仓位过小，请调整数量或全部平仓"
            );
        }
        if size == p.order.qty {
            self.positions.remove(i);
        } else {
            self.positions[i].order.qty -= size;
            self.positions[i].margin -= released;
            self.positions[i].mark = price;
        }
        p.order.qty = size;
        p.mark = price;
        let fee = p.order.fee(price, false);
        let mut net = p.pnl() - fee;
        if p.order.kind == Kind::Swap && !p.order.cross {
            net = net.max(-released);
        }
        self.realized += net + fee;
        self.fees += fee;
        // Preserve the actual slice closed and its own market price, not the
        // original position's (possibly much older) limit instruction.
        p.order.limit = None;
        self.record_event(
            Receipt {
                exchange: None,
                order: p.order,
                price: Some(price),
                entry: Some(p.entry),
                fee,
                margin: released,
            },
            format!("{} {} @ {}", reason, size, price),
            net,
        );
        Ok(())
    }
    pub fn mark(&mut self, market: &str, price: D) -> Result<()> {
        ensure!(
            !market.starts_with("5:") || share::underlying(market).is_some(),
            crate::market::READ_ONLY
        );
        number(&price.to_string())?;
        for p in self
            .positions
            .iter_mut()
            .filter(|p| p.order.market == market)
        {
            p.mark = price;
        }
        let mut idx = 0;
        while idx < self.pending.len() {
            let o = &self.pending[idx];
            if o.market != market
                || if o.long {
                    price > o.limit.unwrap()
                } else {
                    price < o.limit.unwrap()
                }
            {
                idx += 1;
                continue;
            }
            let o = self.pending.remove(idx);
            if let Err(e) = self.fill(&o, price, true) {
                self.record(&o, format!("未成交 · {e}"), D::ZERO);
            }
        }
        let cross_equity = self.balance
            - self.listed_reserve()
            - self
                .positions
                .iter()
                .filter(|p| !p.order.cross)
                .map(|p| p.margin)
                .sum::<D>()
            + self
                .positions
                .iter()
                .filter(|p| p.order.cross)
                .map(Position::pnl)
                .sum::<D>();
        let maintenance: D = self
            .positions
            .iter()
            .filter(|p| p.order.cross)
            .map(Position::maintenance)
            .sum();
        for p in self.positions.clone() {
            let o = &p.order;
            let reason = if o.cross && cross_equity <= maintenance {
                "全仓强平"
            } else if o.market != market {
                continue;
            } else if o.kind == Kind::Swap && !o.cross && p.margin + p.pnl() <= p.maintenance() {
                "逐仓强平"
            } else if o
                .tp
                .is_some_and(|v| if o.long { price >= v } else { price <= v })
            {
                "止盈"
            } else if o
                .sl
                .is_some_and(|v| if o.long { price <= v } else { price >= v })
            {
                "止损"
            } else {
                continue;
            };
            self.close(o.id, None, p.mark, reason)?;
        }
        Ok(())
    }
}
