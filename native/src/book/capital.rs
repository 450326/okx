//! A capital adjustment is a paper cash flow, never a fill or trading profit.
use super::{now, Book, Record, D};
use anyhow::{ensure, Context, Result};

const INVALID: &str = "请输入 0 至 10 亿 USDT，最多 8 位小数";
impl Book {
    pub(crate) fn valid_capital(amount: D) -> bool {
        amount >= D::ZERO && amount <= D::from(1_000_000_000u64) && amount.scale() <= 8
    }
    pub(crate) fn parse_capital(text: &str) -> Result<D> {
        let text = text.trim();
        ensure!(
            !text.is_empty()
                && text.len() <= 32
                && text.bytes().all(|c| c.is_ascii_digit() || c == b'.'),
            INVALID
        );
        let amount = D::from_str_exact(text).context(INVALID)?;
        ensure!(Self::valid_capital(amount), INVALID);
        Ok(amount.normalize())
    }
    pub(crate) fn total_balance(&self) -> D {
        self.balance + self.funding
    }
    pub(crate) fn minimum_balance(&self) -> D {
        self.funding + self.committed()
    }
    pub(crate) fn reset_book(&self) -> Self {
        let mut fresh = Self::default();
        if let Some(next) = self.reset_balance {
            fresh.balance = next;
            fresh.reset_balance = Some(next);
        }
        fresh
    }
    pub(crate) fn adjust_capital(&mut self, total: D) -> Result<()> {
        ensure!(Self::valid_capital(total), INVALID);
        ensure!(
            total >= self.minimum_balance(),
            "余额不能低于资金账户、持仓及委托占用合计"
        );
        let next = total - self.funding;
        let change = next.checked_sub(self.balance).context(INVALID)?;
        ensure!(
            !change.is_zero() || total != self.reset_book().balance,
            "模拟总余额未变化"
        );
        self.sequence = self.sequence.checked_add(1).context("账本超出限制")?;
        self.balance = next;
        self.reset_balance = Some(total);
        self.history.push(Record {
            time: now(),
            id: self.sequence,
            market: "USDT".into(),
            note: format!("调整模拟总余额 · {total} USDT"),
            change,
            balance: next,
            receipt: None,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Order;

    #[test]
    fn respects_funding_open_orders_and_positions_without_changing_pnl() {
        let mut b = Book::default();
        b.transfer(D::from(250), false).unwrap();
        let o = Order {
            market: "0:BTC-USDT-SWAP".into(),
            long: true,
            qty: D::ONE,
            leverage: 5,
            cross: true,
            ..Default::default()
        };
        b.place(o.clone(), D::from(100)).unwrap();
        b.place(
            Order {
                limit: Some(D::from(60)),
                ..o
            },
            D::from(100),
        )
        .unwrap();
        b.mark("0:BTC-USDT-SWAP", D::from(95)).unwrap();
        let before = serde_json::to_vec(&b).unwrap();
        let min = b.minimum_balance();
        assert!(min > D::from(287));
        assert!(b.adjust_capital(min - D::new(1, 8)).is_err());
        assert_eq!(before, serde_json::to_vec(&b).unwrap());
        let stats = (b.fees, b.realized, b.pnl(), b.used(), b.frozen());
        b.adjust_capital(min).unwrap();
        assert!(b.free().is_zero());
        assert_eq!(b.funding, D::from(250));
        assert_eq!((b.fees, b.realized, b.pnl(), b.used(), b.frozen()), stats);
        assert_eq!((b.positions.len(), b.pending.len()), (1, 1));
        b.adjust_capital(D::from(20000)).unwrap();
        assert_eq!(b.free(), D::from(20000) - min);
        let reload: Book = serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
        let reset = reload.reset_book();
        assert_eq!(reset.free(), D::from(20000));
        assert_eq!(reset.total_balance(), D::from(20000));
        assert!(reset.pending.is_empty() && reset.positions.is_empty() && reset.history.is_empty());
    }

    #[test]
    fn bounds_legacy_data_and_zero_balance() {
        for s in [
            "",
            ".",
            "0.123456789",
            "1e6",
            "0x10",
            "-1",
            "1_000",
            "1000000001",
            "1.2.3",
        ] {
            assert!(Book::parse_capital(s).is_err(), "{s}");
        }
        let mut b = Book::default();
        let old = serde_json::to_string(&b).unwrap();
        assert!(!old.contains("reset_balance"));
        b = serde_json::from_str(&old).unwrap();
        assert_eq!(b.reset_book().balance, D::from(10_000));
        b.adjust_capital(Book::parse_capital("0").unwrap()).unwrap();
        assert!(b.free().is_zero() && b.reset_book().balance.is_zero());
        assert!(b.adjust_capital(D::ZERO).is_err());
        b.adjust_capital(Book::parse_capital(" 1000000000 ").unwrap())
            .unwrap();
        assert_eq!(b.total_balance(), D::from(1_000_000_000u64));
        b.reset_balance = Some(-D::ONE);
        assert!(crate::store::Store::check_book(&b).is_err());
    }
}
