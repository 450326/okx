//! Executions used only by the chart. Order timestamps and limit prices are not fills.
use super::*;

#[derive(Debug, PartialEq)]
pub(crate) struct Fill {
    pub market: String,
    pub time_ms: i64,
    pub price: D,
    pub buy: bool,
}

fn side(row: &V) -> Option<bool> {
    match row["side"].as_str()? {
        "buy" => Some(true),
        "sell" => Some(false),
        _ => None,
    }
}

impl Fill {
    fn okx(row: &V, market: &str, kind: &str, symbol: &str) -> Option<Self> {
        if row["instType"] != kind || row["instId"] != symbol || dec(&row["fillSz"]) <= D::ZERO {
            return None;
        }
        let price = dec(&row["fillPx"]);
        // fillTime is execution time in milliseconds. ts can cross a candle boundary.
        let time_ms = s(&row["fillTime"]).parse::<i64>().ok()?;
        if price <= D::ZERO || time_ms <= 0 {
            return None;
        }
        Some(Self {
            market: market.into(),
            time_ms,
            price,
            buy: side(row)?,
        })
    }

    pub(super) fn simulated(row: &V, market: &str, spot: bool) -> Option<Self> {
        if row["status"] != "filled" {
            return None;
        }
        let (buy, qty, price, at) = if spot {
            (side(row)?, "qty", "price", "createdAt")
        } else {
            let buy = match (row["side"].as_str()?, row["action"].as_str()?) {
                ("long", "open") | ("short", "close") => true,
                ("short", "open") | ("long", "close") => false,
                _ => return None,
            };
            (buy, "filledQty", "avgFillPrice", "filledAt")
        };
        let price = dec(&row[price]);
        let time_ms = chrono::DateTime::parse_from_rfc3339(row[at].as_str()?)
            .ok()?
            .timestamp_millis();
        (time_ms > 0 && price > D::ZERO && dec(&row[qty]) > D::ZERO).then(|| Self {
            market: market.into(),
            time_ms,
            price,
            buy,
        })
    }
}

impl Session {
    pub(crate) fn recent_fills(&self, market: &str) -> Result<Vec<Fill>> {
        ensure!(matches!(self.mode, 2 | 3), "仅支持 OKX 直连");
        let (kind, symbol) = match market.split_once(':') {
            Some(("0", id)) if id.ends_with("-USDT-SWAP") => ("SWAP", id),
            Some(("1", id)) if id.ends_with("-USDT") => ("SPOT", id),
            _ => return Ok(vec![]),
        };
        let route = format!(
            "/api/v5/trade/fills?instType={kind}&instId={}&limit=100",
            encoded(symbol)
        );
        let result = self.call(&route, None)?;
        let mut fills = result
            .as_array()
            .context("无法读取成交记录")?
            .iter()
            .filter_map(|r| Fill::okx(r, market, kind, symbol))
            .collect::<Vec<_>>();
        fills.sort_by_key(|f| f.time_ms);
        Ok(fills)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_usable_liquidation_prices_survive_the_snapshot() {
        let mut row = json!({"avgPx":"1980", "liqPx":"1833.5", "upl":"-12", "markPx":"1974"});
        let p = PositionData::from_snapshot(&row, false, 2.into());
        assert_eq!(p.entry, Some(1980.into()));
        assert_eq!(p.pnl, Some((-12).into()));
        assert_eq!(p.liquidation, Some(D::new(18335, 1)));
        for bad in ["", "0", "-1", "unavailable"] {
            row["liqPx"] = json!(bad);
            assert!(PositionData::from_snapshot(&row, false, D::ONE)
                .liquidation
                .is_none());
        }
        let server = json!({"entryPrice":"99", "liquidationPrice":"71", "unrealizedPnl":"5"});
        assert_eq!(
            PositionData::from_snapshot(&server, true, D::ONE).liquidation,
            Some(71.into())
        );
    }

    #[test]
    fn exchange_fills_use_execution_time_and_exact_product() {
        for (kind, symbol, prefix, direction) in [
            ("SPOT", "BTC-USDT", "1", "sell"),
            ("SWAP", "BTC-USDT-SWAP", "0", "buy"),
        ] {
            let market = format!("{prefix}:{symbol}");
            let row = json!({"instId":symbol,"instType":kind,"fillTime":"1788888059999",
                "ts":"1788888060010","fillSz":"0.125","fillPx":"123.45","side":direction});
            let parse = |r: &V| Fill::okx(r, &market, kind, symbol);
            let f = parse(&row).unwrap();
            assert_eq!(f.time_ms, 1788888059999);
            assert_eq!(f.buy, direction == "buy");
            assert_eq!(f.price, D::new(12345, 2));
            for (k, v) in [
                ("instId", "ETH-USDT"),
                ("instType", "MARGIN"),
                ("fillSz", "0"),
                ("fillPx", "-1"),
                ("fillTime", ""),
                ("side", "short"),
            ] {
                let mut bad = row.clone();
                bad[k] = json!(v);
                assert!(parse(&bad).is_none());
            }
        }
    }

    #[test]
    fn simulated_short_close_is_a_buy_and_pending_orders_are_ignored() {
        let mut r = json!({"side":"short","action":"close","filledQty":"1","avgFillPrice":"123",
            "status":"filled","filledAt":"2026-12-26T08:30:00Z"});
        let parse = |r: &V| Fill::simulated(r, "0:BTC-USDT-SWAP", false);
        assert!(parse(&r).unwrap().buy);
        r["action"] = json!("open");
        assert!(!parse(&r).unwrap().buy);
        r["status"] = json!("cancelled");
        assert!(parse(&r).is_none());
    }
}
