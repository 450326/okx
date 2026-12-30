use super::*;
use crate::book::{
    listed::{Action, Trade},
    Book,
};
const T: i64 = 1_798_500_000;
fn quote(product: Product, px: i32) -> Quote {
    Quote {
        venue: Venue::Taifex,
        root: if product == Product::Future {
            "TMF"
        } else {
            "TXO"
        }
        .into(),
        symbol: "TEST-202701".into(),
        product,
        face: if product == Product::Future { 10 } else { 50 }.into(),
        strike: if product == Product::Future { 0 } else { 30000 }.into(),
        fx: 32.into(),
        price: px.into(),
        at: T,
        expiry: T + 3600,
    }
}
fn order(q: &Quote, qty: u32, action: Action) -> Trade {
    Trade {
        quote: q.clone(),
        qty,
        action,
    }
}
fn buy(q: &Quote) -> Trade {
    order(
        q,
        2,
        Action::Open {
            long: true,
            leverage: 1,
        },
    )
}

#[test]
fn short_futures_isolated_partial_close_and_margin() {
    let mut b = Book::default();
    let mut q = quote(Product::Future, 32000);
    let t = order(
        &q,
        2,
        Action::Open {
            long: false,
            leverage: 10,
        },
    );
    let initial = b.balance;
    b.execute_listed(&t, T).unwrap();
    assert_eq!(b.used(), 2000.into());
    assert_eq!(b.free(), 7990.into());
    assert!(b.adjust_capital(1999.into()).is_err());
    q.price = 31680.into();
    q.at += 1;
    assert!(b.mark_listed(&[q.clone()], T + 1).unwrap());
    assert_eq!(b.pnl(), 200.into());
    assert_eq!(b.equity(), 10190.into());
    assert!(b
        .execute_listed(&order(&t.quote, 1, Action::Reduce(1)), T + 1)
        .is_err());
    b.execute_listed(&order(&q, 1, Action::Reduce(1)), T + 1)
        .unwrap();
    assert_eq!(b.used(), 1000.into());
    assert_eq!(b.pnl(), 100.into());
    assert_eq!(b.balance + b.fees, initial + D::from(100));
    q.price = 48000.into();
    q.at += 1;
    b.mark_listed(&[q], T + 2).unwrap();
    assert!(b.listed.is_empty());
    assert_eq!(b.balance + b.fees, initial - D::from(900));
    assert!(b.history.last().unwrap().note.contains("强平"));
}
#[test]
fn puts_calls_expire_or_sell_no_shorting() {
    for (kind, final_px, pnl) in [
        (Product::Call, 30300, 625),
        (Product::Put, 29700, 625),
        (Product::Call, 29000, -312),
    ] {
        let mut b = Book::default();
        let mut q = quote(kind, 100);
        assert!(b
            .execute_listed(
                &order(
                    &q,
                    1,
                    Action::Open {
                        long: false,
                        leverage: 1
                    }
                ),
                T
            )
            .is_err());
        assert!(b
            .execute_listed(
                &order(
                    &q,
                    1,
                    Action::Open {
                        long: true,
                        leverage: 2
                    }
                ),
                T
            )
            .is_err());
        b.execute_listed(&buy(&q), T).unwrap();
        assert_eq!(b.used(), D::new(3125, 1));
        assert!(b
            .execute_listed(&order(&q, 3, Action::Reduce(1)), T)
            .is_err());
        let settle = order(&q, 2, Action::Settle(1, final_px.into()));
        assert!(b.execute_listed(&settle, T).is_err());
        assert!(b.execute_listed(&buy(&q), q.expiry).is_err());
        let mut sell = b.clone();
        b.execute_listed(&settle, q.expiry).unwrap();
        assert_eq!(
            b.realized,
            if pnl < 0 {
                D::new(-3125, 1)
            } else {
                pnl.into()
            }
        );
        assert!(b.listed.is_empty());
        assert!(b.execute_listed(&settle, q.expiry).is_err());
        q.price = 132.into();
        q.at += 1;
        sell.mark_listed(&[q.clone()], T + 1).unwrap();
        sell.execute_listed(&order(&q, 2, Action::Reduce(1)), T + 1)
            .unwrap();
        assert_eq!(sell.realized, D::from(100));
        assert_eq!(sell.used(), D::ZERO);
    }
}
#[test]
fn import_stale_and_spec_guards() {
    use crate::store::Store;
    let mut b = Book::default();
    assert!(serde_json::to_value(&b).unwrap().get("listed").is_none());
    let q = quote(Product::Call, 10);
    assert!(b.execute_listed(&buy(&q), T - 100).is_err());
    assert!(b
        .execute_listed(&buy(&quote(Product::Call, 10000)), T)
        .is_err());
    b.execute_listed(&buy(&q), T).unwrap();
    let mut restored: Book = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
    Store::check_book(&restored).unwrap();
    let mut wrong = q.clone();
    wrong.strike += D::ONE;
    assert!(!restored.mark_listed(&[wrong], T).unwrap());
    restored.listed[0].entry_fx = D::ZERO;
    assert!(Store::check_book(&restored).is_err());
    b.listed.push(b.listed[0].clone());
    assert!(Store::check_book(&b).is_err());
}
#[test]
fn stale_marks_cannot_open_close_or_liquidate_and_zero_cannot_settle() {
    let q = quote(Product::Future, 1000);
    let mut b = Book::default();
    assert!(b.execute_listed(&buy(&q), T + 4).is_err());
    b.execute_listed(&buy(&q), T).unwrap();
    let reduce = order(&q, 1, Action::Reduce(1));
    assert!(b.execute_listed(&reduce, T + 4).is_err());
    let mut bad = q.clone();
    bad.price = D::ONE;
    assert!(!b.mark_listed(&[bad], T + 4).unwrap());
    assert_eq!(b.listed[0].quote, q);
    assert!(b
        .execute_listed(&order(&q, 2, Action::Settle(1, D::ZERO)), q.expiry)
        .is_err());
    assert_eq!(b.listed.len(), 1);
}
#[test]
fn generic_order_routes_reject_dedicated_contracts() {
    use crate::{
        book::{Kind, Order},
        session::Operation,
    };
    for key in ["5:sh600519:perp", "D:CME:MESH27.CME"] {
        let o = Order {
            market: key.into(),
            kind: Kind::Swap,
            long: true,
            qty: D::ONE,
            leverage: 5,
            ..Default::default()
        };
        assert!(Operation::Open(o.clone()).check_market().is_err());
        assert!(Operation::Cancel(key.into()).check_market().is_err());
        if key.starts_with("D:") {
            assert!(Book::default().place(o, 10.into()).is_err());
        }
    }
}
#[test]
#[ignore = "Public endpoints only, no credentials"]
fn live() {
    for venue in [Venue::Cme, Venue::Taifex, Venue::Deribit] {
        for product in [Product::Future, Product::Call, Product::Put] {
            if venue == Venue::Cme && product != Product::Future {
                continue;
            }
            let result = fetch(venue, product, "", Default::default())
                .unwrap_or_else(|e| panic!("{venue:?} {product:?}: {e}"));
            for q in &result {
                q.validate().unwrap();
                if q.at < crate::book::now() - 3 {
                    assert!(q.current(crate::book::now()).is_err());
                }
            }
            println!(
                "verified {venue:?} {product:?} {} series · {}",
                result.len(),
                result[0].symbol
            );
            assert!(result
                .iter()
                .all(|q| q.product == product && q.venue == venue && q.price > D::ZERO));
        }
    }
}
