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
    wallets: Job<Vec<Summary>>,
    okx: Option<Summary>,
    balances: Vec<Summary>,
    multi: Option<Receiver<(usize, Summary)>>,
    snapshots: std::collections::BTreeMap<usize, Summary>,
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
                        let snapshot = networks::fetch(e, &prices).unwrap_or_else(|_| Summary {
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

#[derive(Default)]
struct Display {
    rows: Vec<Row>,
    total: Option<D>,
    partial: bool,
}
impl Display {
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
        self.updated.clear();
        self.balances.clear();
        self.okx = None;
    }
    pub(super) fn refresh(&mut self) {
        if self.account.is_none() && self.wallets.is_none() && self.multi.is_none() {
            self.at = None;
        }
    }
    pub(super) fn pump(
        &mut self,
        ui: &MainWindow,
        (external, local, damaged): (&str, String, bool),
        session: Option<&Session>,
        saved: &[Entry],
    ) {
        if ui.get_page() != 3 && !ui.get_funds_open() {
            return;
        }
        let live = session.filter(|s| s.mode == 3 && ui.get_mode() == 3);
        let sources = Sources {
            account: live.map(|s| s.ai_identity().unwrap_or_default()),
            external: external.to_owned(),
            local,
            damaged,
            saved: saved.to_vec(),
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
        if self.at.is_none_or(|at| at.elapsed().as_secs() >= 60)
            && self.account.is_none()
            && self.wallets.is_none()
            && self.multi.is_none()
        {
            self.at = Some(Instant::now());
            if !cfg!(test) {
                if let Some(session) = live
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
                self.multi = query_networks(saved);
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
                        usd: Some(D::from(128)),
                        id: crate::chain::USDC.into(),
                    },
                    portfolio::Holding {
                        name: "未验证代币".into(),
                        quantity: "0.014".into(),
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
    fn render(&mut self, ui: &MainWindow) {
        let d = self.display();
        let busy = self.account.is_some() || self.wallets.is_some() || self.multi.is_some();
        if !busy {
            self.updated = time_label(now());
            // Wait a full minute after slow lookups, rather than starting another immediately.
            self.at = Some(Instant::now());
        }
        ui.set_funds_stamp(self.updated.as_str().into());
        ui.set_funds_total(usd(d.total).into());
        ui.set_funds_partial(d.partial);
        ui.set_funds_busy(busy);
        ui.set_funds_rows(model(d.rows));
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
    fn watched_addresses_merge_only_on_the_same_network() {
        let mut f = Funds::default();
        f.sources.external = "SOL-A".into();
        f.sources.saved = vec![
            Entry {
                net: "sol".into(),
                address: "SOL-A".into(),
                contract: String::new(),
                local_rpc: false,
            },
            Entry {
                net: "sol".into(),
                address: "SOL-B".into(),
                contract: String::new(),
                local_rpc: false,
            },
            Entry {
                net: "eth".into(),
                address: "same".into(),
                contract: String::new(),
                local_rpc: false,
            },
            Entry {
                net: "bsc".into(),
                address: "same".into(),
                contract: String::new(),
                local_rpc: false,
            },
            Entry {
                net: "xmr".into(),
                address: "private".into(),
                contract: String::new(),
                local_rpc: false,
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
