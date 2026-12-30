//! Manual cash spot orders are distinct from perpetual contracts.
use super::*;
use crate::market::spot_catalog;

pub(super) fn time(r: &V, server: bool) -> i64 {
    if server {
        chrono::DateTime::parse_from_rfc3339(&s(&r["createdAt"]))
            .map(|d| d.timestamp_millis())
            .unwrap_or_default()
    } else {
        s(&r["cTime"]).parse().unwrap_or_default()
    }
}

impl Account {
    pub(super) fn load_cash(&mut self, rows: &[V]) {
        for r in rows {
            // availEq and margin credit are not cash. Never count borrowed funds.
            let amount = dec(&r["availBal"]).min(dec(&r["cashBal"])).max(D::ZERO);
            let coin = s(&r["ccy"]);
            self.cash.insert(coin.clone(), amount);
            if !coin.is_empty() {
                let read = |key: &str| s(&r[key]).parse::<D>().ok();
                self.coins.insert(
                    coin,
                    CurrencyBalance {
                        equity: read("eq"),
                        cash: read("cashBal"),
                        available: read("availBal"),
                        frozen: read("frozenBal"),
                        usd: read("eqUsd"),
                        cost: read("openAvgPx").filter(|n| *n > D::ZERO),
                        pnl: read("spotUpl"),
                        pnl_ratio: read("spotUplRatio"),
                        mark: None,
                    },
                );
            }
        }
        self.spot_loaded = true;
    }
    fn spot_rows(&mut self, rows: &[V], server: bool, pending: bool) {
        if pending {
            self.spot_orders_loaded = true;
            self.orders_partial |= rows.len() >= 100;
        }
        for r in rows.iter().take(100) {
            if !server && r["tdMode"] != "cash" {
                continue;
            }
            let symbol = s(&r[if server { "symbol" } else { "instId" }]);
            let Some(base) = symbol.strip_suffix("-USDT") else {
                continue;
            };
            let raw = s(&r[if server { "orderId" } else { "ordId" }]);
            if raw.is_empty() || base.is_empty() {
                continue;
            }
            let id = format!("{symbol}|{raw}");
            let buy = r["side"] == "buy";
            let qty = s(&r[if server { "qty" } else { "sz" }]);
            let units = if !server
                && r["ordType"] == "market"
                && (r["tgtCcy"] == "quote_ccy" || (s(&r["tgtCcy"]).is_empty() && buy))
            {
                "USDT"
            } else {
                base
            };
            let caption = format!("现货{} · {qty} {units}", if buy { "买入" } else { "卖出" });
            let value = if server {
                s(&r["price"])
            } else if pending || s(&r["avgPx"]).is_empty() {
                s(&r["px"])
            } else {
                s(&r["avgPx"])
            };
            let status = s(&r[if server { "status" } else { "state" }]);
            let item = Item {
                id: id.clone(),
                market: format!("1:{symbol}"),
                order_type: s(&r[if server { "orderType" } else { "ordType" }]),
                attached_stops: super::has_stops(r),
                position: None,
                title: symbol.clone(),
                caption: caption.clone(),
                detail: if pending {
                    "点击撤单".to_string()
                } else {
                    format!("{status} · 详情")
                },
                value,
                gain: buy,
            };
            if pending {
                self.orders.push(item);
            } else {
                if server {
                    self.fills.extend(Fill::simulated(r, &item.market, true));
                }
                self.receipts.insert(
                    id.clone(),
                    order_receipt(r, server, &symbol, &raw, &caption),
                );
                self.history_time.insert(id, time(r, server));
                self.history.push(item);
            }
        }
    }
}

fn spot_symbol(order: &Order) -> Result<&str> {
    let id = order.market.strip_prefix("1:").context("仅支持 OKX 现货")?;
    let base = id.strip_suffix("-USDT").context("仅支持 USDT 现货")?;
    ensure!(
        (base.starts_with('X') || crate::chain::cash_coin(base))
            && base.len() > 1
            && base
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && order.kind == Kind::Spot
            && order.long
            && order.leverage == 1
            && !order.cross
            && !order.high_leverage
            && order.tp.is_none()
            && order.sl.is_none(),
        "仅允许全额现货"
    );
    crate::book::number(&order.qty.normalize().to_string())?;
    Ok(id)
}

fn cash_body(order: &Order, sell: bool, client_id: &str, inst: &V) -> Result<V> {
    let id = spot_symbol(order)?;
    let rule = spot_catalog(std::slice::from_ref(inst))
        .cash
        .get(id)
        .copied()
        .context("账户不支持该现货或市场已暂停")?;
    rule.check(order.qty, order.limit)?;
    ensure!(!client_id.is_empty(), "订单标识无效");
    let mut body = json!({"instId":id,"tdMode":"cash","side":if sell{"sell"}else{"buy"},
        "clOrdId":client_id,"sz":order.qty.normalize().to_string()});
    if let Some(price) = order.limit {
        crate::book::number(&price.normalize().to_string())?;
        body["ordType"] = json!("limit");
        body["px"] = json!(price.normalize().to_string());
    } else {
        body["ordType"] = json!("market");
        body["tgtCcy"] = json!("base_ccy");
        body["banAmend"] = json!(true);
    }
    Ok(body)
}

impl Session {
    // Older simulation servers may not expose spot APIs. Keep their swap
    // snapshots usable and fail closed on manual spot orders.
    pub(super) fn spot_snapshot(&self, a: &mut Account) {
        if self.mode == 1 {
            let simulated = |route: &str| {
                self.call(route, None)
                    .ok()
                    .filter(|v| v["mode"] == "simulation" && v["source"] == "simulation")
            };
            if let Some(v) = simulated("/spot/holdings") {
                if let Some(rows) = v["list"].as_array() {
                    a.cash.insert("USDT".into(), a.available.max(D::ZERO));
                    for row in rows {
                        if let Some(coin) = s(&row["symbol"]).strip_suffix("-USDT") {
                            a.cash
                                .insert(coin.to_string(), dec(&row["qty"]).max(D::ZERO));
                            let read = |key: &str| s(&row[key]).parse::<D>().ok();
                            a.coins.insert(
                                coin.into(),
                                CurrencyBalance {
                                    cash: read("qty"),
                                    cost: read("avgCost"),
                                    mark: read("markPrice"),
                                    pnl: read("unrealizedPnl"),
                                    pnl_ratio: read("roe"),
                                    ..Default::default()
                                },
                            );
                        }
                    }
                    a.spot_loaded = true;
                }
            }
            if let Some(v) = simulated("/spot/orders") {
                if let Some(rows) = v["list"].as_array() {
                    a.spot_rows(rows, true, false);
                }
            }
        } else {
            for (route, pending) in [
                ("/api/v5/trade/orders-pending?instType=SPOT", true),
                ("/api/v5/trade/orders-history?instType=SPOT&limit=40", false),
            ] {
                if let Ok(V::Array(rows)) = self.call(route, None) {
                    a.spot_rows(&rows, false, pending);
                }
            }
        }
    }

    pub(super) fn submit_spot(
        &self,
        o: &Order,
        sell: bool,
        client_id: &str,
        submitted: &mut bool,
    ) -> Result<String> {
        let symbol = spot_symbol(o)?;
        if self.mode == 1 {
            ensure!(
                symbol.starts_with('X') && o.limit.is_none(),
                "服务器模拟仅支持股票代币市价"
            );
            let body = json!({"mode":"simulation","symbol":symbol,"side":if sell{"sell"}else{"buy"},"qty":o.qty.to_string()});
            *submitted = true;
            let result = self.call("/spot/orders", Some(body))?;
            let r = &result["order"];
            ensure!(
                r["symbol"] == symbol && r["status"] == "filled" && !s(&r["orderId"]).is_empty(),
                "服务器现货回报待核对"
            );
            return Ok(format!("现货模拟成交 {}", s(&r["orderId"])));
        }
        ensure!(matches!(self.mode, 2 | 3), "账户已切换");
        let id = encoded(symbol);
        let instruments = self.call(
            &format!("/api/v5/account/instruments?instType=SPOT&instId={id}"),
            None,
        )?;
        let body = cash_body(o, sell, client_id, &instruments[0])?;
        let funds = self.call(
            &format!("/api/v5/account/max-avail-size?instId={id}&tdMode=cash"),
            None,
        )?;
        ensure!(funds[0]["instId"] == symbol, "现货可用余额不可用");
        if sell {
            ensure!(dec(&funds[0]["availSell"]) >= o.qty, "可卖数量不足");
        } else {
            let price = match o.limit {
                Some(px) => px,
                None => crate::market::spot_ask(symbol)?,
            };
            ensure!(
                dec(&funds[0]["availBuy"]) >= o.margin(price) + o.fee(price, false),
                "可用现货余额不足"
            );
        }
        *submitted = true;
        let result = self.call("/api/v5/trade/order", Some(body))?;
        ensure!(
            result[0]["sCode"] == "0" && !s(&result[0]["ordId"]).is_empty(),
            "未获交易所成功回报"
        );
        Ok(format!("OKX 现货委托 {}", s(&result[0]["ordId"])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stock() -> (Order, V) {
        let order = Order {
            market: "1:XAAPL-USDT".into(),
            kind: Kind::Spot,
            qty: D::new(25, 2),
            long: true,
            leverage: 1,
            ..Default::default()
        };
        let inst = json!({"instId":"XAAPL-USDT","baseCcy":"XAAPL","quoteCcy":"USDT","instCategory":"3",
                        "instType":"SPOT","state":"live","lotSz":"0.00001","minSz":"0.01","tickSz":"0.01"});
        (order, inst)
    }
    #[test]
    fn cash_order_side_quantity_and_precision() {
        let (mut o, inst) = stock();
        let buy = cash_body(&o, false, "t1", &inst).unwrap();
        assert_eq!(
            buy,
            json!({"instId":"XAAPL-USDT","clOrdId":"t1","tdMode":"cash","side":"buy",
             "ordType":"market","sz":"0.25","tgtCcy":"base_ccy","banAmend":true})
        );
        o.limit = Some(D::new(18766, 2));
        let sell = cash_body(&o, true, "t2", &inst).unwrap();
        assert_eq!(
            sell,
            json!({"instId":"XAAPL-USDT","clOrdId":"t2","tdMode":"cash","side":"sell",
            "ordType":"limit","px":"187.66","sz":"0.25"})
        );
        o.limit = Some(D::new(187661, 3));
        assert!(cash_body(&o, true, "t3", &inst).is_err());
        o.limit = None;
        for qty in [D::ZERO, D::new(5, 3), D::new(123456, 6)] {
            o.qty = qty;
            assert!(cash_body(&o, false, "t4", &inst).is_err());
        }
    }
    #[test]
    fn solana_exchange_orders_require_a_matching_live_cash_market() {
        let (mut o, mut inst) = stock();
        o.market = "1:SOL-USDT".into();
        inst["instId"] = json!("SOL-USDT");
        inst["baseCcy"] = json!("SOL");
        assert!(cash_body(&o, false, "t", &inst).is_err());
        inst["instCategory"] = json!("1");
        let order = cash_body(&o, true, "t", &inst).unwrap();
        assert_eq!(order["tdMode"], "cash");
        assert_eq!(order["side"], "sell");
        assert!(order.get("lever").is_none());
        inst["state"] = json!("suspend");
        assert!(cash_body(&o, false, "t", &inst).is_err());
        inst["state"] = json!("live");
        inst["instId"] = json!("OTHER-USDT");
        inst["baseCcy"] = json!("OTHER");
        o.market = "1:OTHER-USDT".into();
        assert!(cash_body(&o, false, "t", &inst).is_err());
    }
    #[test]
    fn reject_wrong_instrument_and_margin() {
        let (mut o, inst) = stock();
        for (k, v) in [
            ("instType", "SWAP"),
            ("state", "suspend"),
            ("instCategory", "1"),
            ("instId", "XRP-USDT"),
            ("baseCcy", "XRP"),
            ("minSz", "0"),
        ] {
            let mut bad = inst.clone();
            bad[k] = json!(v);
            assert!(cash_body(&o, false, "t", &bad).is_err());
        }
        o.cross = true;
        assert!(cash_body(&o, true, "t", &inst).is_err());
        o.cross = false;
        o.leverage = 2;
        assert!(cash_body(&o, true, "t", &inst).is_err());
    }
    #[test]
    fn activity_data_preserves_optional_balances_and_order_identity() {
        let mut a = Account::default();
        a.load_cash(&[json!({"ccy":"ETH","eq":"1.5","cashBal":"1.2","availBal":"1.1",
            "openAvgPx":"2310","spotUpl":"-20","spotUplRatio":"-0.03","eqUsd":"3010","frozenBal":""})]);
        let c = &a.coins["ETH"];
        assert_eq!(c.equity, Some(D::new(15, 1)));
        assert!(c.frozen.is_none());
        assert_eq!(c.pnl, Some(D::from(-20)));
        assert_eq!(c.cost, Some(D::from(2310)));
        assert_eq!(a.cash["ETH"], D::new(11, 1));
        a.spot_rows(
            &[json!({"instId":"ETH-USDT","ordId":"987","tdMode":"cash",
            "ordType":"post_only","side":"buy","sz":"1","px":"2100",
            "attachAlgoOrds":[{"tpTriggerPx":"2200"}]})],
            false,
            true,
        );
        assert!(a.spot_orders_loaded && a.orders[0].attached_stops);
        assert_eq!(a.orders[0].market, "1:ETH-USDT");
        assert_eq!(a.orders[0].order_type, "post_only");
    }
    #[test]
    fn cash_does_not_include_margin_credit_and_receipts_keep_units() {
        let mut a = Account::default();
        a.load_cash(&[
            json!({"ccy":"XAAPL","cashBal":"0.9","availBal":"1.1","availEq":"10000"}),
            json!({"ccy":"USDT","cashBal":"0","availBal":"50"}),
        ]);
        assert_eq!(a.cash["XAAPL"], D::new(9, 1));
        assert_eq!(a.cash["USDT"], D::ZERO);
        a.spot_rows(&[json!({"ordId":"9","tdMode":"cash","instId":"XAAPL-USDT","side":"buy","ordType":"market",
              "tgtCcy":"quote_ccy","sz":"72","accFillSz":"0.4","avgPx":"180","fee":"-0.01",
              "feeCcy":"XAAPL","state":"filled","cTime":"1788888000123"})],false,false);
        a.spot_rows(
            &[json!({"ordId":"5","instId":"XAAPL-USDT","tdMode":"cross","side":"buy"})],
            false,
            true,
        );
        assert!(a.orders.is_empty());
        let item = &a.history[0];
        assert!(item.caption.contains("72 USDT"));
        assert!(a.receipts[&item.id].contains("0.4"));
        assert!(a.receipts[&item.id].contains("-0.01"));
        a.spot_rows(
            &[
                json!({"symbol":"XAAPL-USDT","orderId":"spot_1","side":"sell","status":"filled",
            "price":"190","qty":"0.3","fee":"0.01","createdAt":"2026-12-26T08:30:00Z"}),
            ],
            true,
            false,
        );
        assert!(a.receipts["XAAPL-USDT|spot_1"].contains("0.3 XAAPL"));
        assert!(a.history_time["XAAPL-USDT|spot_1"] > 0);
        assert_eq!(a.fills.len(), 1);
        assert!(!a.fills[0].buy);
        assert_eq!(a.fills[0].market, "1:XAAPL-USDT");
    }
}
