use super::{eastmoney_get, em_symbol, group, s, secid, Feed, EM_LIST};
use crate::market::Level;
use chrono::NaiveDateTime;
use rust_decimal::Decimal as D;
use std::thread;

#[derive(Clone, Copy, Default)]
struct Quote {
    price: D,
    shares: Option<u64>,
}
#[derive(Default)]
struct Book {
    stamp: i64,
    sides: [[Quote; 5]; 2],
}
fn parse(feed: Feed, body: &str, id: &str) -> Option<Book> {
    let f = feed.fields(body, id)?;
    let time = match feed {
        Feed::Tencent => NaiveDateTime::parse_from_str(f[30], "%Y%m%d%H%M%S"),
        Feed::Sina => {
            NaiveDateTime::parse_from_str(&format!("{} {}", f[30], f[31]), "%Y-%m-%d %H:%M:%S")
        }
    }
    .ok()?;
    let mut b = Book {
        stamp: time.and_utc().timestamp() - 8 * 3600,
        ..Book::default()
    };
    for (i, q) in b.sides.iter_mut().flatten().enumerate() {
        let (price, size, scale) = match feed {
            Feed::Sina => (f[11 + 2 * i], f[10 + 2 * i], 1),
            Feed::Tencent => (f[9 + 2 * i], f[10 + 2 * i], 100),
        };
        q.price = price.parse().unwrap_or_default();
        q.shares = size
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_mul(scale))
            .filter(|&n| n > 0);
    }
    Some(b)
}
// The public Eastmoney list reports top prices, not five levels of sizes.
fn best(id: &str) -> Option<Book> {
    let sec = secid(id).ok()?;
    let v = eastmoney_get(&format!(
        "{EM_LIST}/ulist.np/get?fltt=2&invt=2&secids={sec}&fields=f12,f13,f31,f32,f124"
    ))
    .ok()?;
    let row = &v["data"]["diff"][0];
    if em_symbol(row)? != id {
        return None;
    }
    let mut b = Book {
        stamp: row["f124"].as_i64()?,
        ..Book::default()
    };
    for (side, key) in ["f31", "f32"].into_iter().enumerate() {
        b.sides[side][0].price = s(&row[key]).parse().unwrap_or_default();
    }
    Some(b)
}
fn consensus(mut quotes: Vec<Quote>) -> Option<(D, Option<u64>)> {
    quotes.retain(|q| q.price > D::ZERO);
    if quotes.len() < 2 {
        return None;
    }
    quotes.sort_by_key(|q| q.price);
    let price = quotes[quotes.len() / 2].price;
    // Require a second vote for this price. Never synthesize an off-tick midpoint.
    quotes.retain(|q| q.price == price);
    if quotes.len() < 2 {
        return None;
    }
    let mut sizes: Vec<_> = quotes.iter().filter_map(|q| q.shares).collect();
    sizes.sort_unstable();
    // Tencent reports rounded lots. Reject a large discrepancy instead of averaging stale liquidity.
    let shares = match sizes.as_slice() {
        [a, b] if b - a <= 100.max(b / 5) => Some(a + (b - a).div_ceil(2)),
        _ => None,
    };
    Some((price, shares))
}
fn combine(mut books: Vec<Book>) -> Vec<Level> {
    let Some(latest) = books.iter().map(|b| b.stamp).max() else {
        return vec![];
    };
    let local = |ts: i64| ts.saturating_add(28800);
    books.retain(|b| {
        let t = local(b.stamp);
        // Some feeds keep updating the timestamp but freeze the book at lunch/close.
        let noon = (11 * 3600 + 1800)..(13 * 3600);
        let same_break = noon.contains(&(t % 86400)) && noon.contains(&(local(latest) % 86400));
        b.stamp > 0
            && t / 86400 == local(latest) / 86400
            && (same_break || t % 86400 >= 15 * 3600 || b.stamp.abs_diff(latest) <= 60)
    });
    let mut sides = [vec![], vec![]];
    for (side, out) in sides.iter_mut().enumerate() {
        let mut previous = None;
        for i in 0..5 {
            let Some((price, qty)) = consensus(books.iter().map(|b| b.sides[side][i]).collect())
            else {
                break;
            };
            if previous.is_some_and(|p| if side == 0 { price >= p } else { price <= p }) {
                break;
            }
            out.push((price, qty));
            previous = Some(price);
        }
    }
    if let (Some(bid), Some(ask)) = (sides[0].first(), sides[1].first()) {
        if bid.0 >= ask.0 {
            return vec![];
        }
    }
    (0..sides[0].len().max(sides[1].len()))
        .map(|i| {
            let cell = |side: usize| {
                sides[side].get(i).map_or_else(
                    || ("—".into(), "—".into()),
                    |(p, n)| {
                        (
                            format!("{p:.2}"),
                            n.map_or_else(|| "—".into(), |n| n.to_string()),
                        )
                    },
                )
            };
            let (bp, bq) = cell(0);
            let (ap, aq) = cell(1);
            (bp, bq, ap, aq)
        })
        .collect()
}
pub fn depth(id: &str) -> Vec<Level> {
    if !matches!(group(id), Some(2..=4)) {
        return vec![];
    }
    let get = |feed: Feed| parse(feed, &feed.get(&[id]).ok()?, id);
    let books = thread::scope(|scope| {
        let sina = scope.spawn(|| get(Feed::Sina));
        let qq = scope.spawn(|| get(Feed::Tencent));
        [
            best(id),
            sina.join().ok().flatten(),
            qq.join().ok().flatten(),
        ]
        .into_iter()
        .flatten()
        .collect()
    });
    combine(books)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn book(feed: Feed) -> Book {
        let mut f = vec![String::from("0"); 36];
        f[2] = "600519".into();
        for i in 0..10 {
            let price = if i < 5 { 100 - i } else { 96 + i };
            let j = 2 * i;
            if feed == Feed::Tencent {
                f[9 + j] = price.to_string();
                f[10 + j] = "2".into();
            } else {
                f[11 + j] = price.to_string();
                f[10 + j] = "204".into();
            }
        }
        let body = if feed == Feed::Tencent {
            f[30] = "20261228161448".into();
            format!("v_sh600519=\"{}\";", f.join("~"))
        } else {
            f[30] = "2026-12-28".into();
            f[31] = "15:34:59".into();
            format!("var hq_str_sh600519=\"{}\";", f.join(","))
        };
        parse(feed, &body, "sh600519").unwrap()
    }
    #[test]
    fn lunchtime_timestamps_cannot_be_combined_with_afternoon_trades() {
        let midnight = 20_000_i64 * 86_400 - 28_800;
        let pair = |a: i64, b: i64| {
            let mut books = vec![book(Feed::Sina), book(Feed::Tencent)];
            books[0].stamp = midnight + a;
            books[1].stamp = midnight + b;
            combine(books)
        };
        assert_eq!(pair(11 * 3600 + 1800, 12 * 3600 + 330).len(), 5);
        assert!(pair(11 * 3600 + 1800, 13 * 3600 + 1).is_empty());
        assert!(pair(10 * 3600, 10 * 3600 + 65).is_empty());
    }
    #[test]
    fn median_shares_quotes_and_bad_snapshots() {
        let a = book(Feed::Tencent);
        let b = book(Feed::Sina);
        let mut third = Book {
            stamp: a.stamp,
            ..Book::default()
        };
        third.sides[0][0].price = D::from(999);
        let out = combine(vec![a, b, third]);
        assert_eq!(out.len(), 5);
        assert_eq!(
            out[0],
            ("100.00".into(), "202".into(), "101.00".into(), "202".into())
        );
        assert_eq!(out[4].0, "96.00");
        assert!(combine(vec![book(Feed::Sina)]).is_empty());
        let mut old = book(Feed::Sina);
        old.stamp -= 86400;
        assert!(combine(vec![book(Feed::Tencent), old]).is_empty());
        let mut pair = vec![book(Feed::Tencent), book(Feed::Sina)];
        for b in &mut pair {
            b.sides[0][0].price = D::from(110)
        }
        assert!(combine(pair).is_empty());
        assert!(depth("sh000001").is_empty());
    }
}
