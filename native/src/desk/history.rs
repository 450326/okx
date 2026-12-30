use super::*;
use crate::book::Record;
use std::fmt::Write;

impl Desk {
    pub(super) fn history_detail(&self, key: &str) -> Result<String> {
        const STALE: &str = "记录已更新，请重新选择";
        if self.session.is_some() {
            return self.account.receipts.get(key).cloned().context(STALE);
        }
        // A single order id can have a pending event, a fill and multiple
        // partial closes. The append-only ledger index identifies the event.
        let (index, id) = key.split_once(':').context(STALE)?;
        let r = self
            .book
            .history
            .get(index.parse::<usize>()?)
            .filter(|r| r.id.to_string() == id)
            .context(STALE)?;
        Ok(local_detail(r, &self.name(&r.market)))
    }
}

fn local_detail(r: &Record, name: &str) -> String {
    let time = chrono::DateTime::from_timestamp(r.time, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default();
    let mut out = format!(
        "{name}   ·   本地模拟\n{time}\n\n订单 / 持仓编号    {}\n记录    {}\n",
        r.id, r.note
    );
    if let Some(v) = &r.receipt {
        let o = &v.order;
        if let Some(fill) = &v.exchange {
            let unit = fill.cash.symbol();
            let _ = writeln!(
                out,
                "A 股模拟兑换 · {}\n支付    {} {}\n实际到账    {} {}\n最低到账    {} {}",
                if fill.sell { "卖出" } else { "买入" },
                fill.pay,
                fill.input(&o.market),
                fill.receive,
                fill.output(&o.market),
                fill.minimum,
                fill.output(&o.market)
            );
            let _ = writeln!(out,"成交价    {} {unit}\n参考行情    {} CNY\n参考汇率    1 USD ≈ {} CNY\n手续费    {} {unit}",
                v.price.unwrap_or_default(),fill.cny,fill.rate,v.fee);
            if fill.sell {
                let _ = writeln!(out, "卖出净收益    {} {unit}", r.change);
            }
            let _ = write!(out, "本地模拟 · USDC 与 USDT 按 1:1 共用余额");
            return out;
        }
        let closed = v.entry.is_some();
        let side = match (o.kind, o.long, closed) {
            (Kind::Swap, true, false) => "开多",
            (Kind::Swap, false, false) => "开空",
            (Kind::Swap, true, true) => "平多",
            (Kind::Swap, false, true) => "平空",
            (_, _, true) => "卖出",
            _ => "买入",
        };
        let product = match o.kind {
            Kind::Spot => "现货",
            Kind::Swap => "永续",
            Kind::Event => "预测市场",
        };
        let _ = writeln!(out, "市场    {product}   ·   {side}");
        if o.kind == Kind::Swap {
            let _ = writeln!(
                out,
                "保证金模式    {}   ·   {}×",
                if o.cross { "全仓" } else { "逐仓" },
                o.leverage
            );
        }
        if let Some(limit) = o.limit {
            let _ = writeln!(out, "委托价    {limit} USDT");
        } else {
            out.push_str("委托类型    市价\n");
        }
        let _ = writeln!(out, "数量    {}", o.qty);
        if let Some(entry) = v.entry {
            let _ = writeln!(out, "开仓均价    {entry} USDT");
        }
        if let Some(price) = v.price {
            let _ = writeln!(out, "成交价    {price} USDT");
            if let Some(value) = o.qty.checked_mul(price) {
                let _ = writeln!(out, "成交金额    {} USDT", fmt(value, 12));
            }
            if o.kind == Kind::Swap {
                let _ = writeln!(
                    out,
                    "{}保证金    {} USDT",
                    if closed { "释放" } else { "占用" },
                    v.margin
                );
            }
            let _ = writeln!(out, "手续费    {} USDT", v.fee);
            if closed {
                let _ = writeln!(out, "平仓净收益    {} USDT", r.change);
            }
        }
        for (key, value) in [("止盈价", o.tp), ("止损价", o.sl)] {
            if let Some(value) = value {
                let _ = writeln!(out, "{key}    {value} USDT");
            }
        }
    } else if r.market == "USDT" || crate::derivatives::valid_record(&r.market) {
        let _ = write!(
            out,
            "交易账户变动    {} USDT\n交易账户余额    {} USDT",
            r.change, r.balance
        );
        return out;
    } else {
        out.push_str("旧版记录，仅显示已保存信息。\n");
    }
    let _ = write!(
        out,
        "\n余额变动    {} USDT\n变动后余额    {} USDT",
        r.change, r.balance
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn event_receipts_survive_serialization_and_legacy_books_are_unchanged() {
        let mut book = Book::default();
        assert_eq!(book.free(), D::from(10000));
        let order = Order {
            market: "1:XAAPL-USDT".to_string(),
            kind: Kind::Spot,
            long: true,
            leverage: 1,
            qty: 2.into(),
            limit: Some(100.into()),
            ..Default::default()
        };
        book.place(order, 110.into()).unwrap();
        book.mark("1:XAAPL-USDT", 100.into()).unwrap();
        book.close(1, Some(D::new(5, 1)), 120.into(), "卖出")
            .unwrap();
        let data = serde_json::to_vec(&book).unwrap();
        let new: Book = serde_json::from_slice(&data).unwrap();
        assert_eq!(new.history.len(), 3);
        assert_eq!(new.history[0].id, new.history[2].id);
        assert!(new.history[0].receipt.as_ref().unwrap().price.is_none());
        let fill = new.history[1].receipt.as_ref().unwrap();
        assert_eq!(fill.price, Some(D::from(100)));
        assert_eq!(fill.fee, D::new(4, 2));
        let close = new.history[2].receipt.as_ref().unwrap();
        assert_eq!(close.order.qty, D::new(5, 1));
        assert_eq!(close.entry, Some(D::from(100)));
        assert_eq!(close.price, Some(D::from(120)));
        assert_eq!(close.fee, D::new(3, 2));
        let mut legacy = serde_json::to_value(&book).unwrap();
        legacy["balance"] = serde_json::json!("8000");
        for r in legacy["history"].as_array_mut().unwrap() {
            r.as_object_mut().unwrap().remove("receipt");
        }
        let old: Book = serde_json::from_value(legacy).unwrap();
        assert_eq!(old.balance, D::from(8000));
        assert!(local_detail(&old.history[0], "XAAPL").contains("旧版记录"));
    }
}
