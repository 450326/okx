use super::*;
use serde_json::json;
use slint::{platform, Model};

fn sample(t: i64) -> V {
    json!({"market_cap_usd":1900000000000u64,"volume_24h_usd":50000000000u64,
        "bitcoin_dominance_percentage":52.60,"market_cap_change_24h":-2.71,
        "volume_24h_change_24h":10.45,"last_updated":t})
}

#[test]
fn global_sources_have_consistent_units_and_no_invented_change() {
    let t = now();
    let data = sample(t);
    let first = Market::parse(&data, false, t).unwrap();
    assert_eq!(amount(first.cap, true), "1.90万亿");
    assert_eq!(amount(first.volume, true), "500.0亿");
    assert_eq!(change(first.cap_change), "-2.71%");
    assert_eq!(change(first.volume_change), "+10.45%");
    assert!(Market::parse(&data, false, t + 86401).is_err());
    let alt = json!({"data":{"total_market_cap":{"usd":first.cap},"total_volume":{"usd":first.volume},
        "market_cap_percentage":{"btc":52.60},"updated_at":t}});
    let other = Market::parse(&alt, true, t).unwrap();
    assert_eq!(other.dominance, first.dominance);
    assert_eq!(change(other.volume_change), "—");
    assert_eq!(other.volume, first.volume);
    let mut broken = data;
    broken["bitcoin_dominance_percentage"] = json!(134);
    assert!(Market::parse(&broken, false, t).is_err());
}

fn event(title: &str, url: &str, t: i64) -> V {
    json!({"title":title,"url":url,"pTime":(t*1000).to_string()})
}

#[test]
fn official_announcements_only_sorted_with_activities_and_no_future_events() {
    let t = now();
    let a = event(
        "交易活动说明",
        "https://www.okx.com/zh-hans/help/sample-event",
        t - 5,
    );
    let mut notices = vec![
        a.clone(),
        a,
        event("市场公告", "https://www.okx.com/help/markets", t),
        event("尚未发布", "https://www.okx.com/help/future", t + 1),
    ];
    for invalid in [
        "https://www.okx.com.evil.invalid/help/slug",
        "http://www.okx.com/help/slug",
        "https://www.okx.com/help/../login",
        "https://www.okx.com/help/post?redirect=other",
        "https://www.okx.com@evil.invalid/help/slug",
        "https://www.okx.com/help/%2fpath",
    ] {
        notices.push(event("活动", invalid, t - 1));
    }
    let result = Feed::parse(&json!({"data":[{"details":notices}]}), t).unwrap();
    assert_eq!(result.items.len(), 2);
    assert_eq!(result.items[0].title, "市场公告");
    assert!(result.items[1].activity());
    assert!(Feed::parse(&json!({"code":"429"}), t).is_err());
}

#[test]
fn signed_software_note_is_one_short_clause() {
    let (version, notes) = crate::updates::published_notes().unwrap();
    assert!(!version.is_empty());
    let short = brief(&notes);
    assert!(!short.is_empty() && short.chars().count() <= 28);
    assert_eq!(brief("新增价格预警。其他内容请查看详情。"), "新增价格预警");
    assert!(brief(&"测".repeat(120)).chars().count() <= 28);
    assert!(brief(&"long ".repeat(30)).chars().count() <= 60);
}

#[test]
#[ignore = "Read-only public market statistics and official support feed"]
fn live_public_home_feeds() {
    let m = Market::fetch().unwrap();
    let feed = Feed::fetch(true).unwrap();
    assert!(m.valid(now()) && !feed.items.is_empty());
    println!(
        "verified {} public notices and market statistics",
        feed.items.len()
    );
}

pub(in crate::desk) fn exercise(
    d: &mut Desk,
    ui: &MainWindow,
    snap: &impl Fn(&str),
    tap: &impl Fn(f32, f32),
) {
    let at = now();
    d.home.market = Some(Market::parse(&sample(at), false, at).unwrap());
    d.home.feed = Feed::parse(
        &json!({"data":[{"details":[
            event("交易活动说明","https://www.okx.com/zh-hans/help/event",at-3600),
            event("关于部分交易对最小下单数量调整的公告","https://www.okx.com/help/notice",at-60),
            event("交易服务维护时间安排","https://www.okx.com/help/maintenance",at-3660)
        ]}]}),
        at,
    )
    .unwrap();
    d.home.zh = Some(true);
    d.home.last_render.take();
    d.render(ui);
    let pane = ui.get_home_info();
    assert_eq!(pane.featured.row_count(), 3);
    assert_eq!(pane.items.row_count(), 4);
    assert_eq!(pane.featured.row_data(0).unwrap().name, "活动");
    assert_eq!(pane.unit, "USD");
    let mut content = updater::Updater::default();
    let local = |s: &str| std::array::from_fn(|_| s.to_owned());
    content.content.guides.push(crate::updates::catalog::Card {
        name: local("【活动】体验活动"),
        body: local("说明"),
    });
    assert_eq!(d.home.notices(&content, 0)[0].value, "体验活动");
    ui.set_currency(2);
    d.home.render(ui, &d.updater, Some((D::from(7), at)));
    assert_eq!(ui.get_home_info().cap, "13.30万亿");
    d.home.render(ui, &d.updater, Some((D::from(7), at - 601)));
    assert_eq!(ui.get_home_info().unit, "USD");
    ui.set_currency(0);
    d.render(ui);
    platform::update_timers_and_animations();
    tap(300., 342.);
    assert!(ui.get_bulletins_open());
    assert!(!ui.get_can_switch_page());
    assert!(d
        .action(ui, "home-notice", "https://www.okx.com/help/not-in-feed")
        .is_err());
    snap("home-notices");
    tap(234., 357.);
    snap("home-updates");
    ui.invoke_navigate_back();
    assert!(!ui.get_bulletins_open());
    d.home.stats_failed = true;
    d.home.news_failed = true;
    d.home.last_render.take();
    d.render(ui);
    assert!(ui.get_home_info().cached && ui.get_home_info().stale_news);
    d.home.stats_failed = false;
    d.home.news_failed = false;
    d.home.last_render.take();
    d.render(ui);
}
