//! Display-only USD portfolio. No totals here may be used to size an order.
use super::{
    chain::{job, poll, short, Job},
    model, Instant, MainWindow, Row, Session, D,
};
use crate::chain::networks::{self, Entry};
use crate::{
    book::now,
    chain::portfolio::{self, Summary},
    time_label,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default, PartialEq)]
struct Sources {
    account: Option<String>,
    external: String,
    local: String,
    damaged: bool,
    saved: Vec<Entry>,
}
impl Sources {
    fn owners(&self) -> Vec<String> {
        let mut owners = vec![];
        if !self.external.is_empty() {
            owners.push(self.external.clone());
        }
        if !self.local.is_empty() && self.local != self.external {
            owners.push(self.local.clone());
        }
        for entry in &self.saved {
            if entry.net == "sol" && !owners.contains(&entry.address) {
                owners.push(entry.address.clone());
            }
        }
        owners
    }
}

#[derive(Default)]
pub(super) struct Funds {
    sources: Sources,
    at: Option<Instant>,
    updated: String,
    account: Job<Summary>,
    deferred_valuation: bool,
    wallets: Job<Vec<Summary>>,
    okx: Option<Summary>,
    balances: Vec<Summary>,
    multi: Option<Receiver<(usize, Summary)>>,
    snapshots: std::collections::BTreeMap<usize, Summary>,
    real: Option<D>,
    test: Option<D>,
}
fn query_networks(entries: &[Entry]) -> Option<Receiver<(usize, Summary)>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let requests = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.net != "sol" && e.queryable())
        .map(|(i, e)| (i, e.clone()))
        .collect::<Vec<_>>();
    if requests.is_empty() {
        return None;
    }
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let prices = networks::prices();
        let index = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..requests.len().min(4) {
                scope.spawn(|| {
                    while let Some((i, e)) = requests.get(index.fetch_add(1, Ordering::Relaxed)) {
                        let read = if e.is_test() {
                            networks::fetch_test
                        } else {
                            networks::fetch
                        };
                        let snapshot = read(e, &prices).unwrap_or_else(|_| Summary {
                            partial: true,
                            ..Default::default()
                        });
                        if send.send((*i, snapshot)).is_err() {
                            break;
                        }
                    }
                });
            }
        });
    });
    Some(receive)
}
fn usd(n: Option<D>) -> String {
    match n {
        None => "—".into(),
        Some(n) if !n.is_zero() && n.abs() < D::new(1, 2) => if n.is_sign_negative() {
            "−<0.01"
        } else {
            "<0.01"
        }
        .into(),
        Some(n) => format!("{n:.2}"),
    }
}

pub(super) fn test_rows(group: &Summary) -> Vec<Row> {
    group
        .holdings
        .iter()
        .map(|h| {
            let unit = h
                .unit_price
                .map(|p| format!("≈ $ {}", p.normalize()))
                .unwrap_or_else(|| "—".into());
            let id = if h.id.is_empty() {
                String::new()
            } else {
                format!(" · {}", short(&h.id))
            };
            Row {
                key: "test-coin".into(),
                name: format!("{}{}", h.name, id).into(),
                meta: unit.into(),
                value: usd(h.usd).into(),
                detail: h.quantity.as_str().into(),
                up: h.usd.is_none(),
                ..Default::default()
            }
        })
        .collect()
}

#[derive(Default)]
struct Display {
    rows: Vec<Row>,
    total: Option<D>,
    partial: bool,
    test_total: Option<D>,
    test_partial: bool,
}
impl Display {
    fn add_test(&mut self, title: &str, entry: &Entry, item: Option<&Summary>) {
        let mut missing = false;
        if entry.queryable() {
            missing = item.is_none_or(|s| s.partial || s.total.is_none());
            if let Some(v) = item.and_then(|s| s.total) {
                if let Some(sum) = self.test_total.unwrap_or_default().checked_add(v) {
                    self.test_total = Some(sum)
                } else {
                    missing = true;
                }
            }
            self.test_partial |= missing;
        }
        self.rows.push(Row {
            key: "test".into(),
            name: title.into(),
            meta: short(&entry.address).into(),
            value: usd(item.and_then(|s| s.total)).into(),
            flag: true,
            up: missing,
            detail: if !entry.queryable() {
                "仅收款"
            } else if missing {
                "估值不完整"
            } else {
                "测试网"
            }
            .into(),
            ..Default::default()
        });
        if let Some(group) = item {
            self.rows.extend(test_rows(group));
        }
    }
    fn add(&mut self, title: &str, meta: &str, item: Option<&Summary>, expected: bool) {
        let value = item.and_then(|v| v.total);
        let missing = expected && (value.is_none() || item.is_some_and(|v| v.partial));
        self.partial |= missing;
        if let Some(n) = value {
            if let Some(next) = self.total.unwrap_or_default().checked_add(n) {
                self.total = Some(next)
            } else {
                self.partial = true
            }
        }
        self.rows.push(Row {
            key: if meta.is_ascii() && meta.len() >= 32 {
                "address"
            } else {
                ""
            }
            .into(),
            name: title.into(),
            meta: meta.into(),
            flag: true,
            up: missing,
            value: usd(value).into(),
            detail: if missing { "估值不完整" } else { "" }.into(),
            ..Default::default()
        });
        if let Some(group) = item {
            for h in &group.holdings {
                self.rows.push(Row {
                    name: h.name.as_str().into(),
                    meta: short(&h.id).into(),
                    value: usd(h.usd).into(),
                    detail: h.quantity.as_str().into(),
                    key: h.id.as_str().into(),
                    up: h.usd.is_none(),
                    ..Default::default()
                });
            }
        }
    }
}

impl Funds {
    fn display(&self) -> Display {
        let mut d = Display::default();
        let src = &self.sources;
        let live = src.account.is_some();
        d.add(
            "OKX 实盘",
            if live {
                "全账户估值"
            } else {
                "未连接实盘"
            },
            self.okx.as_ref(),
            live,
        );
        let ext = !src.external.is_empty();
        let mut wallets = self.balances.iter();
        d.add(
            "外部钱包",
            if ext {
                &src.external
            } else {
                "未连接钱包"
            },
            if ext { wallets.next() } else { None },
            ext,
        );
        let local = !src.local.is_empty();
        let same = local && src.external == src.local;
        let meta = if same {
            "与外部钱包同地址，已计入"
        } else if local {
            &src.local
        } else if src.damaged {
            "钱包读取失败"
        } else {
            "尚未创建"
        };
        d.add(
            "应用钱包",
            meta,
            if local && !same { wallets.next() } else { None },
            (local && !same) || src.damaged,
        );
        for (idx, entry) in src.saved.iter().enumerate() {
            let Ok(network) = networks::network_by_id(&entry.net) else {
                continue;
            };
            if network.test {
                d.add_test(network.label, entry, self.snapshots.get(&idx));
                continue;
            }
            let sol = entry.net == "sol";
            if sol && (entry.address == src.external || entry.address == src.local) {
                d.add(network.label, "地址相同，已计入", None, false);
            } else if !entry.queryable() {
                d.add(network.label, "隐私地址 · 仅收款", None, false);
            } else {
                let summary = if sol {
                    wallets.next()
                } else {
                    self.snapshots.get(&idx)
                };
                let note = if entry.private() {
                    "本机钱包 · 只读"
                } else {
                    &entry.address
                };
                d.add(network.label, note, summary, true);
            }
        }
        d
    }
    pub(super) fn invalidate(&mut self) {
        self.at = None;
        self.account = None;
        self.wallets = None;
        self.multi = None;
        self.snapshots.clear();
        self.real = None;
        self.test = None;
        self.updated.clear();
        self.balances.clear();
        self.okx = None;
    }
    pub(super) fn refresh(&mut self) {
        if self.account.is_none() && self.wallets.is_none() && self.multi.is_none() {
            self.at = None;
        }
    }
    // Match each snapshot to the owner list used by the request. Exchange totals
    // belong to the account view and must never be listed again as wallet tokens.
    pub(super) fn wallet_holdings(&self, show_test: bool) -> Vec<(String, &portfolio::Holding)> {
        let mut rows = Vec::new();
        for (owner, summary) in self.sources.owners().iter().zip(&self.balances) {
            let label = format!("Solana · {}", short(owner));
            rows.extend(summary.holdings.iter().map(|h| (label.clone(), h)));
        }
        for (index, summary) in &self.snapshots {
            let Some(entry) = self.sources.saved.get(*index) else {
                continue;
            };
            let Ok(network) = networks::network_by_id(&entry.net) else {
                continue;
            };
            if entry.net == "sol" || network.test && !show_test {
                continue;
            }
            let tag = if network.test { "测试网 · " } else { "" };
            let label = format!("{tag}{} · {}", network.label, short(&entry.address));
            rows.extend(summary.holdings.iter().map(|h| (label.clone(), h)));
        }
        rows
    }
    pub(super) fn wallet_status(&self) -> (bool, bool) {
        let loading = self.wallets.is_some() || self.multi.is_some();
        let partial = self.sources.damaged
            || self.sources.owners().len() != self.balances.len()
            || self.balances.iter().any(|summary| summary.partial)
            || self.sources.saved.iter().enumerate().any(|(i, entry)| {
                entry.net != "sol"
                    && entry.queryable()
                    && self.snapshots.get(&i).is_none_or(|s| s.partial)
            });
        (loading, partial)
    }
    pub(super) fn pump(
        &mut self,
        ui: &MainWindow,
        (external, local, damaged): (&str, String, bool),
        session: Option<&Session>,
        addresses: &super::addresses::Panel,
    ) -> bool {
        let on_home = ui.get_page() == 0 && (ui.get_home_all() || ui.get_show_test());
        let view = ui.get_trade_filter();
        let on_wallets = ui.get_page() == 1 && view.assets && matches!(view.holdings, 0 | 3);
        if !on_home && !on_wallets && ui.get_page() != 3 && !ui.get_funds_open() {
            return false;
        }
        let live = session.filter(|s| s.mode == 3 && ui.get_mode() == 3);
        let sources = Sources {
            account: live.map(|s| s.ai_identity().unwrap_or_default()),
            external: external.to_owned(),
            local,
            damaged,
            saved: addresses.visible(ui.get_show_test()),
        };
        let mut dirty = false;
        if self.sources != sources {
            // Dropping both receivers rejects late results from a previous login or wallet.
            *self = Self {
                sources,
                ..Default::default()
            };
            dirty = true;
        }
        // Looking at wallet tokens on the ticket does not need OKX's all-account
        // valuation. Fetch that only when returning to the portfolio or home.
        if (self.at.is_none_or(|at| at.elapsed().as_secs() >= 60)
            || self.deferred_valuation && !on_wallets)
            && self.account.is_none()
            && self.wallets.is_none()
            && self.multi.is_none()
        {
            self.at = Some(Instant::now());
            self.deferred_valuation = on_wallets && live.is_some();
            if !cfg!(test) {
                if let Some(session) = live
                    .filter(|_| !on_wallets)
                    .filter(|_| {
                        self.sources
                            .account
                            .as_ref()
                            .is_some_and(|id| !id.is_empty())
                    })
                    .cloned()
                {
                    self.account = job(move || portfolio::okx(&session));
                }
                self.multi = query_networks(&self.sources.saved);
                let owners = self.sources.owners();
                if !owners.is_empty() {
                    self.wallets = job(move || Ok(portfolio::wallets(&owners)));
                }
            }
            dirty = true;
        }
        if let Some(rx) = &self.multi {
            loop {
                match rx.try_recv() {
                    Ok((index, data)) => {
                        self.snapshots.insert(index, data);
                        dirty = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.multi = None;
                        dirty = true;
                        break;
                    }
                }
            }
        }
        if let Some(r) = poll(&mut self.account) {
            self.okx = r.ok();
            dirty = true;
        }
        if let Some(r) = poll(&mut self.wallets) {
            self.balances = r.unwrap_or_default();
            dirty = true;
        }
        if dirty {
            self.render(ui);
        }
        dirty && on_wallets
    }
    #[cfg(test)]
    pub(super) fn test_example(&mut self, ui: &MainWindow) {
        self.balances = vec![
            Summary {
                total: Some(D::from(80)),
                ..Default::default()
            },
            Summary {
                total: Some(D::from(200)),
                ..Default::default()
            },
        ];
        let index = self.sources.saved.iter().position(Entry::is_test).unwrap();
        self.snapshots.insert(
            index,
            Summary {
                total: Some(D::from(120)),
                partial: false,
                holdings: vec![portfolio::Holding {
                    name: "ETH".into(),
                    quantity: "0.04".into(),
                    unit_price: Some(D::from(3000)),
                    usd: Some(D::from(120)),
                    id: String::new(),
                }],
            },
        );
        self.render(ui);
    }
    #[cfg(test)]
    pub(super) fn example(&mut self, ui: &MainWindow) {
        self.balances = vec![
            Summary {
                total: Some(D::from(128)),
                partial: true,
                holdings: vec![
                    portfolio::Holding {
                        name: "USDC".into(),
                        quantity: "128.01".into(),
                        unit_price: Some(D::ONE),
                        usd: Some(D::from(128)),
                        id: crate::chain::USDC.into(),
                    },
                    portfolio::Holding {
                        name: "未验证代币".into(),
                        quantity: "0.014".into(),
                        unit_price: None,
                        usd: None,
                        id: crate::chain::SOL.into(),
                    },
                ],
            },
            Summary {
                total: Some(D::new(3245, 2)),
                ..Default::default()
            },
        ];
        self.render(ui);
        assert_eq!(ui.get_funds_total(), "160.45");
    }
    // Display-only totals must never enter Book, Account, order sizing or the P&L curve.
    fn combined(&self, local: D, other: Option<D>, show_test: bool, rate: D) -> Option<D> {
        let mut value = local;
        for n in [other, self.real, if show_test { self.test } else { None }]
            .into_iter()
            .flatten()
        {
            value = value.checked_add(n)?;
        }
        value.checked_mul(rate)
    }
    fn render(&mut self, ui: &MainWindow) {
        let d = self.display();
        let busy = self.account.is_some() || self.wallets.is_some() || self.multi.is_some();
        if !busy {
            self.updated = time_label(now());
            // Wait a full minute after slow lookups, rather than starting another immediately.
            self.at = Some(Instant::now());
        }
        self.real = d.total;
        self.test = d.test_total;
        ui.set_test_total(usd(d.test_total).into());
        ui.set_test_partial(d.test_partial);
        ui.set_funds_stamp(self.updated.as_str().into());
        ui.set_funds_total(usd(d.total).into());
        ui.set_funds_partial(d.partial);
        ui.set_funds_busy(busy);
        ui.set_funds_rows(model(d.rows));
    }
}

impl super::Desk {
    pub(super) fn clear_funds(&mut self, ui: &MainWindow) {
        self.funds = Default::default();
        ui.set_test_total("—".into());
        ui.set_test_partial(false);
        ui.set_funds_total("—".into());
        ui.set_funds_rows(model(vec![]));
        ui.set_funds_partial(false);
        ui.set_funds_busy(false);
        ui.set_funds_stamp("".into());
    }
    pub(super) fn render_overview(&self, ui: &MainWindow) {
        if !ui.get_home_all() {
            return;
        }
        let local = self.book.equity() + self.book.funding;
        // OKX totalBal already includes the live trading account.
        let other = self
            .session
            .as_ref()
            .filter(|s| matches!(s.mode, 1 | 2))
            .map(|_| self.account.equity);
        let rate = if ui.get_currency() == 2 {
            self.fx.map(|v| v.0).unwrap_or(D::ONE)
        } else {
            D::ONE
        };
        ui.set_home_local(usd(Some(local)).into());
        ui.set_home_remote(other.map(|v| usd(Some(v))).unwrap_or_default().into());
        ui.set_home_total(usd(self.funds.combined(local, other, ui.get_show_test(), rate)).into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn summary(x: i64) -> Summary {
        Summary {
            total: Some(D::from(x)),
            ..Default::default()
        }
    }
    #[test]
    fn totals_are_opt_in_and_never_merge_chains_or_double_count_live_equity() {
        let addr = "0xde709f2102306220921060314715629080e2fb77";
        let mut f = Funds::default();
        f.sources.saved = ["eth", "sepolia", "bsc-test"]
            .map(|net| {
                networks::network_by_id(net)
                    .unwrap()
                    .validate(addr, "", false)
                    .unwrap()
            })
            .to_vec();
        f.sources.account = Some("live".into());
        f.okx = Some(summary(800));
        for (i, v) in [75, 25, 100].into_iter().enumerate() {
            f.snapshots.insert(i, summary(v));
        }
        let d = f.display();
        assert_eq!(d.total, Some(D::from(875)));
        assert_eq!(d.test_total, Some(D::from(125)));
        assert!(!d.partial && !d.test_partial);
        f.real = d.total;
        f.test = d.test_total;
        let local = D::from(10000);
        assert_eq!(f.combined(local, None, false, D::ONE), Some(D::from(10875)));
        assert_eq!(f.combined(local, None, true, D::ONE), Some(D::from(11000)));
        assert_eq!(
            f.combined(local, Some(D::from(300)), true, D::from(7)),
            Some(D::from(79100))
        );
        assert_eq!(f.combined(D::MAX, None, true, D::ONE), None);
        f.snapshots.remove(&1);
        let d = f.display();
        assert!(d.test_partial && !d.partial && d.test_total == Some(D::from(100)));
        assert_eq!(d.total, Some(D::from(875)));
        f.invalidate();
        assert_eq!(f.combined(local, None, true, D::ONE), Some(local));
    }
    #[test]
    fn trade_wallet_rows_keep_owner_and_network_boundaries() {
        let mut f = Funds::default();
        f.sources.external = "shared".into();
        f.sources.local = "shared".into();
        f.sources.saved = ["sol", "eth", "sepolia"]
            .map(|net| Entry {
                net: net.into(),
                address: "shared".into(),
                contract: String::new(),
                local_rpc: false,
                test_price: None,
            })
            .to_vec();
        let wallet = |name: &str| Summary {
            holdings: vec![portfolio::Holding {
                name: name.into(),
                quantity: "1".into(),
                id: String::new(),
                usd: None,
                unit_price: None,
            }],
            ..Default::default()
        };
        f.balances.push(wallet("SOL"));
        f.snapshots.insert(1, wallet("ETH"));
        f.snapshots.insert(2, wallet("ETH"));
        f.okx = Some(wallet("exchange"));
        assert_eq!(f.wallet_holdings(false).len(), 2);
        let all = f.wallet_holdings(true);
        assert_eq!(all.len(), 3);
        assert!(all[2].0.contains("测试网"));
        assert_eq!(all[0].1.name, "SOL");
        assert_ne!(all[1].0, all[2].0);
    }
    #[test]
    fn watched_addresses_merge_only_on_the_same_network() {
        let mut f = Funds::default();
        f.sources.external = "SOL-A".into();
        f.sources.saved = vec![
            Entry {
                net: "sol".into(),
                address: "SOL-A".into(),
                contract: String::new(),
                local_rpc: false,
                test_price: None,
            },
            Entry {
                net: "sol".into(),
                address: "SOL-B".into(),
                contract: String::new(),
                local_rpc: false,
                test_price: None,
            },
            Entry {
                net: "eth".into(),
                address: "same".into(),
                contract: String::new(),
                local_rpc: false,
                test_price: None,
            },
            Entry {
                net: "bsc".into(),
                address: "same".into(),
                contract: String::new(),
                local_rpc: false,
                test_price: None,
            },
            Entry {
                net: "xmr".into(),
                address: "private".into(),
                contract: String::new(),
                local_rpc: false,
                test_price: None,
            },
        ];
        assert_eq!(f.sources.owners(), ["SOL-A", "SOL-B"]);
        f.balances = vec![summary(10), summary(20)];
        f.snapshots.insert(2, summary(30));
        assert!(f.display().partial);
        f.snapshots.insert(3, summary(40));
        assert_eq!(f.display().total, Some(D::from(100)));
        assert!(!f.display().partial);
        assert!(query_networks(&f.sources.saved[4..]).is_none());
        f.invalidate();
        assert!(f.display().total.is_none());
    }
    #[test]
    fn wallet_is_counted_once_and_unavailable_is_not_zero() {
        let mut f = Funds::default();
        assert!(f.display().total.is_none());
        assert!(!f.display().partial);
        f.sources.external = "SOL-A".into();
        f.sources.local = "SOL-A".into();
        assert_eq!(f.sources.owners(), ["SOL-A"]);
        assert!(f.display().partial);
        f.balances = vec![summary(9)];
        f.sources.account = Some("live".into());
        f.okx = Some(summary(21));
        assert_eq!(f.display().total, Some(D::from(30)));
        assert!(!f.display().partial);
        f.sources.local = "SOL-B".into();
        assert_eq!(f.sources.owners(), ["SOL-A", "SOL-B"]);
        assert!(f.display().partial);
        f.balances.push(summary(3));
        assert_eq!(f.display().total, Some(D::from(33)));
        assert!(!f.display().partial);
        f.balances[0].partial = true;
        assert!(f.display().partial);
        assert_eq!(usd(Some(D::new(1, 4))), "<0.01");
    }
}
