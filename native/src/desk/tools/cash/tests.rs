use super::*;

fn plan(way: Way, c: &Catalog) -> Plan {
    let from = c.from[0].clone();
    Plan {
        way,
        amount: from.amount.unwrap(),
        from,
        to: c.to.first().cloned(),
    }
}

#[test]
fn transfers_are_between_own_accounts_only_and_never_use_borrowing() {
    for (way, from, to) in [(Way::IntoTrading, "6", "18"), (Way::IntoFunding, "18", "6")] {
        let balances = json!([{"ccy":"BTC","availBal":"0","maxWd":"0"},{"ccy":"USDT","availBal":"4","maxWd":"3","maxWdEx":"50"}]);
        let c = parse(way, &balances).unwrap();
        let mut p = plan(way, &c);
        assert_eq!(
            p.amount,
            D::from(if way == Way::IntoFunding { 3 } else { 4 })
        );
        c.check(&p).unwrap();
        let (route, body) = p.request("f555").unwrap();
        assert_eq!(route, "/api/v5/asset/transfer");
        assert_eq!(
            body,
            json!({"from":from,"to":to,"ccy":"USDT","type":"0","amt":p.amount.to_string(),"clientId":"f555","loanTrans":false,"omitPosRisk":"false"})
        );
        let mut row = body;
        row["transId"] = json!("a");
        let result = json!([row]);
        assert!(p.receipt(&result, "f555").is_ok());
        assert!(p.receipt(&result, "different").is_err());
        p.amount += D::ONE;
        assert!(c.check(&p).is_err());
        assert!(p.receipt(&result, "f555").is_err());
    }
}

#[test]
fn conversion_rechecks_the_entire_balance_and_verifies_execution() {
    let mut c = parse(
        Way::Convert,
        &json!([{"fromData":[{"fromCcy":"ADA","fromAmt":"2.5"}],"toCcy":["USDT","OKB"]}]),
    )
    .unwrap();
    let p = plan(Way::Convert, &c);
    c.check(&p).unwrap();
    let (route, body) = p.request("local").unwrap();
    assert_eq!(route, "/api/v5/trade/easy-convert");
    assert_eq!(body, json!({"fromCcy":["ADA"],"toCcy":"USDT","source":"1"}));
    let mut report = json!([{"status":"running","fromCcy":"ADA","toCcy":"USDT"}]);
    assert!(p.receipt(&report, "").unwrap().1);
    report[0]["status"] = json!("filled");
    assert!(p.receipt(&report, "").is_err());
    report[0]["fillToSz"] = json!("1.12");
    report[0]["fillFromSz"] = json!("2.50");
    assert!(!p.receipt(&report, "").unwrap().1);
    c.from[0].amount = Some(3.into());
    assert!(c.check(&p).is_err());
}

#[test]
fn repay_requires_a_user_selected_asset_and_acceptance_is_not_settlement() {
    let c=parse(Way::Repay,&json!([{"debtData":[{"debtCcy":"USDC","debtAmt":"100"}],"repayData":[{"repayCcy":"ETH","repayAmt":"0.25"}]}])).unwrap();
    let p = plan(Way::Repay, &c);
    let mut t = Tools {
        way: Some(Way::Repay),
        ..Default::default()
    };
    t.set_catalog(c);
    assert!(t.to.is_none());
    t.catalog.check(&p).unwrap();
    let (route, body) = p.request("local").unwrap();
    assert_eq!(route, "/api/v5/trade/one-click-repay-v2");
    assert_eq!(body, json!({"debtCcy":"USDC","repayCcyList":["ETH"]}));
    assert!(
        p.receipt(
            &json!([{"debtCcy":"USDC","repayCcyList":["ETH"],"ts":"111"}]),
            ""
        )
        .unwrap()
        .1
    );
    assert!(p
        .receipt(
            &json!([{"debtCcy":"USDC","repayCcyList":["BTC"],"ts":"111"}]),
            ""
        )
        .is_err());
    t.catalog.to[0].amount = Some(D::ONE);
    assert!(t.catalog.check(&p).is_err());
    t.catalog.to[0].amount = p.to.as_ref().unwrap().amount;
    t.catalog.from[0].amount = Some(90.into());
    assert!(t.catalog.check(&p).is_err());
}

#[test]
fn malformed_lists_cannot_offer_a_funds_action() {
    assert!(parse(Way::IntoTrading, &json!([{"ccy":"BTC","availBal":"a"}])).is_err());
    assert!(parse(
        Way::IntoTrading,
        &json!([{"ccy":"ETH","availBal":"1"},{"ccy":"ETH","availBal":"2"}])
    )
    .is_err());
    assert!(parse(
        Way::IntoTrading,
        &json!([{"ccy":"ETH/USDT","availBal":"1"}])
    )
    .is_err());
    assert!(parse(Way::Repay, &json!([])).unwrap().from.is_empty());
    let mut data = json!({"mode":"simulation","source":"simulation","list":[{"symbol":"XAAPL-USDT","qty":"0.01","markPrice":"200"},{"symbol":"XTSLA-USDT","qty":"1","markPrice":"200"},{"symbol":"BTC-USDT","qty":"0.001","markPrice":"1000"}]});
    assert_eq!(server_holdings(&data).unwrap().from.len(), 1);
    data["mode"] = json!("live");
    assert!(server_holdings(&data).is_err());
}
