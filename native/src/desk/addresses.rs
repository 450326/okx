use super::{model, MainWindow, Row, Store};
use crate::chain::networks::{network_by_id, Entry, Network, NETWORKS};
use anyhow::{bail, ensure, Context, Result};

const KEY: &str = "watch-addresses-v1";
const LIMIT: usize = 32;

#[derive(Default)]
pub(super) struct Panel {
    pub(super) entries: Vec<Entry>,
    blocked: bool,
    previous: Option<String>,
    choice: Option<&'static Network>,
    selected: Option<usize>,
}
impl Panel {
    pub(super) fn init(store: &Store) -> Self {
        Self::load(store).unwrap_or_else(|_| Self {
            blocked: true,
            ..Default::default()
        })
    }
    fn load(store: &Store) -> Result<Self> {
        let data = store.get::<Vec<Entry>>(KEY)?;
        let previous = data.as_ref().map(serde_json::to_string).transpose()?;
        let entries = data.unwrap_or_default();
        ensure!(entries.len() <= LIMIT, "地址过多");
        for (i, entry) in entries.iter().enumerate() {
            entry.check()?;
            ensure!(!entries[..i].iter().any(|a| a.same(entry)), "地址重复");
        }
        Ok(Self {
            entries,
            previous,
            ..Default::default()
        })
    }
    fn save(&mut self, store: &Store, entries: Vec<Entry>) -> Result<()> {
        ensure!(!self.blocked, "地址列表无法读取，请保留本机数据");
        let next = serde_json::to_string(&entries)?;
        store
            .compare_set(KEY, self.previous.as_deref(), &next)
            .context("地址列表已变化，请重新打开")?;
        self.entries = entries;
        self.previous = Some(next);
        Ok(())
    }
    fn page(&mut self, ui: &MainWindow, page: i32) -> Result<()> {
        ui.set_watch_page(page);
        ui.set_watch_note("".into());
        ui.set_watch_address("".into());
        ui.set_watch_contract("".into());
        ui.set_watch_rpc(false);
        ui.set_watch_qr(Default::default());
        ui.set_watch_can_open(false);
        ui.set_watch_private(false);
        ui.set_watch_evm(false);
        ui.set_watch_rows(model(vec![]));
        match page {
            0 => {
                self.selected = None;
                self.choice = None;
            }
            1 => {
                self.selected = None;
                self.choice = None;
                let rows = self
                    .entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| {
                        let network = network_by_id(&e.net).ok()?;
                        Some(Row {
                            key: i.to_string().into(),
                            name: network.label.into(),
                            meta: super::chain::short(&e.address).into(),
                            value: if e.queryable() {
                                network.unit
                            } else {
                                "仅收款"
                            }
                            .into(),
                            ..Default::default()
                        })
                    })
                    .collect();
                ui.set_watch_rows(model(rows));
                if self.blocked {
                    ui.set_watch_note("地址列表无法读取，请保留本机数据".into());
                }
            }
            2 => {
                ui.set_watch_rows(model(
                    NETWORKS
                        .iter()
                        .map(|n| Row {
                            key: n.id.into(),
                            name: n.label.into(),
                            value: n.unit.into(),
                            ..Default::default()
                        })
                        .collect(),
                ));
            }
            3 => {
                let network = self.choice.context("请选择主网")?;
                ui.set_watch_name(network.label.into());
                ui.set_watch_evm(network.evm());
                ui.set_watch_private(network.id == "xmr");
                ui.set_watch_rpc_available(
                    network.id == "xmr" && !cfg!(any(target_os = "android", target_os = "ios")),
                );
                ui.set_watch_net(network.id.into());
            }
            4 | 5 => {
                let entry = self
                    .selected
                    .and_then(|i| self.entries.get(i))
                    .context("请选择地址")?;
                let network = network_by_id(&entry.net)?;
                ui.set_watch_name(network.label.into());
                ui.set_watch_net(network.id.into());
                ui.set_watch_private(entry.private());
                ui.set_watch_address(entry.address.as_str().into());
                ui.set_watch_contract(entry.contract.as_str().into());
                ui.set_watch_rpc(entry.local_rpc);
                ui.set_watch_can_open(entry.wallet_link().is_some());
                ui.set_watch_qr(crate::remote::link::pair::qr(&entry.address)?);
            }
            _ => bail!("请重新打开"),
        }
        Ok(())
    }
    pub(super) fn action(&mut self, ui: &MainWindow, store: &Store, op: &str, arg: &str) {
        if let Err(e) = self.act(ui, store, op, arg) {
            ui.set_watch_note(e.to_string().into());
        }
    }
    fn act(&mut self, ui: &MainWindow, store: &Store, op: &str, arg: &str) -> Result<()> {
        let page = ui.get_watch_page();
        match (page, op) {
            (0, "open") => {
                *self = Self::init(store);
                self.page(ui, 1)
            }
            (1, "add") => {
                ensure!(self.entries.len() < LIMIT, "最多保存 32 个地址");
                self.page(ui, 2)
            }
            (2, "choose") => {
                self.choice = Some(network_by_id(arg)?);
                self.page(ui, 3)
            }
            (3, "save") => {
                let network = self.choice.context("请选择主网")?;
                let e = network.validate(
                    &ui.get_watch_address(),
                    &ui.get_watch_contract(),
                    ui.get_watch_rpc() && ui.get_watch_rpc_available(),
                )?;
                ensure!(
                    !self.entries.iter().any(|a| a.same(&e)),
                    "同一网络的地址已添加"
                );
                ensure!(self.entries.len() < LIMIT, "最多保存 32 个地址");
                let mut next = self.entries.clone();
                next.push(e);
                self.save(store, next)?;
                self.selected = Some(self.entries.len() - 1);
                self.page(ui, 4)
            }
            (1, "view") => {
                let i = arg.parse::<usize>()?;
                ensure!(i < self.entries.len(), "请选择地址");
                self.selected = Some(i);
                self.page(ui, 4)
            }
            (4, "open-wallet") => {
                let link = self
                    .selected
                    .and_then(|i| self.entries.get(i))
                    .and_then(Entry::wallet_link)
                    .context("请在对应钱包中操作")?;
                crate::news::open_link(&link)?;
                ui.set_watch_note("请在外部钱包核对网络和账户".into());
                Ok(())
            }
            (4, "remove") => self.page(ui, 5),
            (5, "confirm") => {
                let i = self.selected.context("请选择地址")?;
                ensure!(i < self.entries.len(), "请选择地址");
                let mut next = self.entries.clone();
                next.remove(i);
                self.save(store, next)?;
                self.page(ui, 1)
            }
            (_, "back") => self.page(
                ui,
                match page {
                    1 => 0,
                    3 => 2,
                    5 => 4,
                    _ => 1,
                },
            ),
            _ => bail!("请重新打开"),
        }
    }
}
