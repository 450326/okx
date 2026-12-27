mod multi;
use super::{model, MainWindow, Row, Store};
use crate::chain::networks::{network_by_id, Entry, Network, NETWORKS, TESTNETS};
use anyhow::{bail, ensure, Context, Result};

const KEY: &str = "watch-addresses-v1";
const TEST_KEY: &str = "watch-test-addresses-v1";
const LIMIT: usize = 32;

#[derive(Default)]
struct Book {
    entries: Vec<Entry>,
    blocked: bool,
    previous: Option<String>,
}
#[derive(Default)]
pub(super) struct Panel {
    main: Book,
    tests: Book,
    testing: bool,
    session: multi::Session,
    lookup: super::chain::Job<crate::chain::portfolio::Summary>,
    choice: Option<&'static Network>,
    selected: Option<usize>,
}
impl Book {
    fn init(store: &Store, key: &str) -> Self {
        Self::load(store, key).unwrap_or_else(|_| Self {
            blocked: true,
            ..Default::default()
        })
    }
    fn load(store: &Store, key: &str) -> Result<Self> {
        let data = store.get::<Vec<Entry>>(key)?;
        let previous = data.as_ref().map(serde_json::to_string).transpose()?;
        let entries = data.unwrap_or_default();
        ensure!(entries.len() <= LIMIT, "地址过多");
        for (i, entry) in entries.iter().enumerate() {
            entry.check()?;
            ensure!(entry.is_test() == (key == TEST_KEY), "请确认网络");
            ensure!(!entries[..i].iter().any(|a| a.same(entry)), "地址重复");
        }
        Ok(Self {
            entries,
            previous,
            ..Default::default()
        })
    }
    fn save(&mut self, store: &Store, key: &str, entries: Vec<Entry>) -> Result<()> {
        ensure!(!self.blocked, "地址列表无法读取，请保留本机数据");
        let next = serde_json::to_string(&entries)?;
        store
            .compare_set(key, self.previous.as_deref(), &next)
            .context("地址列表已变化，请重新打开")?;
        self.entries = entries;
        self.previous = Some(next);
        Ok(())
    }
}
impl Panel {
    pub(super) fn init(store: &Store) -> Self {
        Self {
            main: Book::init(store, KEY),
            tests: Book::init(store, TEST_KEY),
            ..Default::default()
        }
    }
    fn current(&self) -> &Book {
        if self.testing {
            &self.tests
        } else {
            &self.main
        }
    }
    pub(super) fn entries(&self) -> &[Entry] {
        &self.current().entries
    }
    pub(super) fn visible(&self, show_test: bool) -> Vec<Entry> {
        let mut entries = self.main.entries.clone();
        if show_test {
            entries.extend_from_slice(&self.tests.entries)
        }
        entries
    }
    fn save(&mut self, store: &Store, entries: Vec<Entry>) -> Result<()> {
        ensure!(
            entries.iter().all(|e| e.is_test() == self.testing),
            "请确认网络"
        );
        if self.testing {
            self.tests.save(store, TEST_KEY, entries)
        } else {
            self.main.save(store, KEY, entries)
        }
    }
    pub(super) fn pump(&mut self, ui: &MainWindow, store: &Store) {
        self.pump_flow(ui, store);
        if let Some(result) = super::chain::poll(&mut self.lookup) {
            ui.set_watch_busy(false);
            match result {
                Ok(s) => {
                    ui.set_watch_rows(model(super::funds::test_rows(&s)));
                    if s.partial {
                        ui.set_watch_note("估值不完整".into());
                    }
                }
                Err(_) => ui.set_watch_note("余额查询失败，请稍后刷新".into()),
            }
        }
    }
    fn page(&mut self, ui: &MainWindow, page: i32) -> Result<()> {
        self.lookup = None;
        ui.set_watch_busy(false);
        ui.set_watch_test(self.testing);
        ui.set_watch_price("".into());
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
                    .entries()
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
                if self.current().blocked {
                    ui.set_watch_note("地址列表无法读取，请保留本机数据".into());
                }
            }
            2 => {
                ui.set_watch_rows(model(
                    (if self.testing { TESTNETS } else { NETWORKS })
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
                let network = self.choice.context("请确认网络")?;
                ui.set_watch_name(network.label.into());
                ui.set_watch_evm(network.evm());
                ui.set_watch_private(network.unit == "XMR");
                ui.set_watch_rpc_available(
                    network.unit == "XMR" && !cfg!(any(target_os = "android", target_os = "ios")),
                );
                ui.set_watch_net(network.id.into());
            }
            4 | 5 => {
                let entry = self
                    .selected
                    .and_then(|i| self.entries().get(i))
                    .context("请选择地址")?;
                let network = network_by_id(&entry.net)?;
                ui.set_watch_name(network.label.into());
                ui.set_watch_net(network.id.into());
                ui.set_watch_private(entry.private());
                ui.set_watch_address(entry.address.as_str().into());
                ui.set_watch_contract(entry.contract.as_str().into());
                ui.set_watch_rpc(entry.local_rpc && entry.queryable());
                ui.set_watch_price(
                    entry
                        .test_price
                        .map(|p| p.normalize().to_string())
                        .unwrap_or_default()
                        .into(),
                );
                ui.set_watch_can_open(entry.wallet_link().is_some());
                ui.set_watch_qr(crate::remote::link::pair::qr(&entry.receive_payload()?)?);
            }
            _ => bail!("请重新打开"),
        }
        Ok(())
    }
    pub(super) fn action(&mut self, ui: &MainWindow, store: &Store, op: &str, arg: &str) {
        if ui.get_wallet_flow() != 0 || matches!(op, "multi" | "external-create") {
            if let Err(e) = self.flow_action(ui, store, op, arg) {
                if ui.get_wallet_flow() != 0 {
                    ui.set_wallet_note(e.to_string().into());
                } else {
                    ui.set_watch_note(e.to_string().into());
                }
            }
            return;
        }
        if let Err(e) = self.act(ui, store, op, arg) {
            ui.set_watch_note(e.to_string().into());
        }
        if ui.get_watch_page() == 1 {
            ui.set_multi_exists(
                crate::chain::multi::saved(store, self.testing).map_or(true, |v| v.is_some()),
            );
        }
    }
    fn act(&mut self, ui: &MainWindow, store: &Store, op: &str, arg: &str) -> Result<()> {
        let page = ui.get_watch_page();
        match (page, op) {
            (0, "open") => {
                *self = Self::init(store);
                self.page(ui, 1)
            }
            (1 | 2, "environment") => {
                ensure!(matches!(arg, "main" | "test"), "请确认网络");
                self.testing = arg == "test";
                self.choice = None;
                self.selected = None;
                self.page(ui, page)
            }
            (1, "add") => {
                ensure!(self.entries().len() < LIMIT, "最多保存 32 个地址");
                self.page(ui, 2)
            }
            (2, "choose") => {
                let network = network_by_id(arg)?;
                ensure!(network.test == self.testing, "请确认网络");
                self.choice = Some(network);
                self.page(ui, 3)
            }
            (3, "save") => {
                let network = self.choice.context("请确认网络")?;
                let mut e = network.validate(
                    &ui.get_watch_address(),
                    &ui.get_watch_contract(),
                    ui.get_watch_rpc() && ui.get_watch_rpc_available(),
                )?;
                if !e.contract.is_empty() {
                    e.set_test_price(parse_price(ui)?)?;
                }
                ensure!(
                    !self.entries().iter().any(|a| a.same(&e)),
                    "同一网络的地址已添加"
                );
                ensure!(self.entries().len() < LIMIT, "最多保存 32 个地址");
                let mut next = self.entries().to_vec();
                next.push(e);
                self.save(store, next)?;
                self.selected = Some(self.entries().len() - 1);
                self.page(ui, 4)
            }
            (1, "view") => {
                let i = arg.parse::<usize>()?;
                ensure!(i < self.entries().len(), "请选择地址");
                self.selected = Some(i);
                self.page(ui, 4)
            }
            (4, "set-price") if self.testing => {
                let i = self.selected.context("请选择地址")?;
                let mut next = self.entries().to_vec();
                let e = next.get_mut(i).context("请选择地址")?;
                ensure!(!e.contract.is_empty(), "请确认网络");
                e.set_test_price(parse_price(ui)?)?;
                self.save(store, next)?;
                self.page(ui, 4)?;
                ui.set_watch_note("参考价已保存".into());
                Ok(())
            }
            (4, "lookup") if self.testing && self.lookup.is_none() => {
                let e = self
                    .selected
                    .and_then(|i| self.entries().get(i))
                    .context("请选择地址")?
                    .clone();
                ensure!(e.queryable(), "仅限收款");
                ui.set_watch_rows(model(vec![]));
                ui.set_watch_note("".into());
                ui.set_watch_busy(true);
                self.lookup = super::chain::job(move || {
                    use crate::chain::networks;
                    networks::fetch_test(&e, &networks::prices())
                });
                Ok(())
            }
            (4, "open-wallet") => {
                let link = self
                    .selected
                    .and_then(|i| self.entries().get(i))
                    .and_then(Entry::wallet_link)
                    .context("请在对应钱包中操作")?;
                crate::news::open_link(&link)?;
                ui.set_watch_note("请在外部钱包核对网络和账户".into());
                Ok(())
            }
            (4, "remove") => self.page(ui, 5),
            (5, "confirm") => {
                let i = self.selected.context("请选择地址")?;
                ensure!(i < self.entries().len(), "请选择地址");
                let mut next = self.entries().to_vec();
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

fn parse_price(ui: &MainWindow) -> Result<Option<super::D>> {
    let input = ui.get_watch_price();
    let text = input.trim();
    if text.is_empty() {
        return Ok(None);
    }
    ensure!(
        text.len() <= 30 && text.bytes().all(|b| b.is_ascii_digit() || b == b'.'),
        "请为自定义测试代币填写正数参考价"
    );
    Ok(Some(
        super::D::from_str_exact(text).context("请为自定义测试代币填写正数参考价")?,
    ))
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
pub(super) fn exercise(
    ui: &MainWindow,
    store: &Store,
    tap: &impl Fn(f32, f32),
    snap: &impl Fn(&str),
) {
    use slint::{ComponentHandle, LogicalSize, Model};
    use std::time::{Duration, Instant};
    let mut panel = Panel::init(store);
    // Keep the test account and its addresses away from all balance services.
    let finish = |panel: &mut Panel| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while ui.get_wallet_busy() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(12));
            panel.pump(ui, store);
        }
    };
    panel.action(ui, store, "open", "");
    ui.set_desktop(false);
    ui.set_light(false);
    ui.window().set_size(LogicalSize::new(390., 844.));
    snap("multi-home");
    panel.action(ui, store, "multi", "");
    assert_eq!(ui.get_wallet_flow(), 1);
    assert!(!ui.get_multi_exists());
    for (w, h) in [(320., 568.), (390., 844.), (951., 669.), (1366., 768.)] {
        ui.window().set_size(LogicalSize::new(w, h));
        ui.set_desktop(w > 1000.);
        snap("multi-create");
    }
    ui.set_desktop(false);
    ui.window().set_size(LogicalSize::new(390., 844.));
    // Tap the actual buttons. Compare only artificial input rendered in memory.
    slint::platform::update_timers_and_animations();
    let _ = ui.window().take_snapshot().unwrap();
    tap(334., 324.); // ABC
    assert_eq!(ui.global::<crate::Editing>().get_letters(), 1);
    snap("multi-keyboard");
    tap(42., 414.); // q
    tap(130., 545.); // Aa
    tap(42., 414.);
    tap(42., 370.);
    tap(56., 545.); // symbols
    tap(42., 414.);
    assert_eq!(ui.get_wallet_pass(), "qQ1!");
    tap(202., 545.); // delete
    assert_eq!(ui.get_wallet_pass(), "qQ1");
    let sample = |y: usize| {
        let buf = ui.window().take_snapshot().unwrap();
        buf.as_bytes()
            .chunks_exact(buf.width() as usize * 4)
            .skip(y)
            .take(35)
            .flat_map(|row| row[31 * 4..161 * 4].iter().copied())
            .collect::<Vec<_>>()
    };
    let masked = sample(306);
    tap(282., 324.);
    assert!(masked != sample(306));
    tap(282., 324.);
    assert!(masked == sample(306));
    ui.invoke_navigate_back();
    slint::platform::update_timers_and_animations();
    let _ = ui.window().take_snapshot().unwrap();
    tap(334., 379.);
    assert_eq!(ui.global::<crate::Editing>().get_letters(), 2);
    tap(42., 471.);
    assert_eq!(ui.get_wallet_repeat(), "q");
    assert_eq!(ui.get_wallet_pass(), "qQ1");
    let second = sample(362);
    tap(282., 379.);
    assert!(second != sample(362) && masked == sample(306));
    ui.invoke_navigate_back();
    assert_eq!(ui.global::<crate::Editing>().get_letters(), 0);
    assert_eq!(ui.get_wallet_flow(), 1);
    let example = "ExampleAlpha12!";
    ui.set_wallet_pass(example.into());
    ui.set_wallet_repeat("different-phrase".into());
    panel.action(ui, store, "submit", "");
    assert!(!ui.get_wallet_note().is_empty());
    assert!(ui.get_wallet_pass().is_empty() && ui.get_wallet_repeat().is_empty());
    assert!(!ui.get_wallet_busy());
    ui.set_wallet_pass(example.into());
    ui.set_wallet_repeat(example.into());
    panel.action(ui, store, "submit", "");
    finish(&mut panel);
    assert_eq!(ui.get_wallet_flow(), 4);
    let encrypted = ui.get_wallet_code();
    assert!(encrypted.starts_with("OKXM1-") && !encrypted.contains(example));
    assert!(panel.entries().is_empty());
    panel.action(ui, store, "reveal", "");
    assert_eq!(ui.get_wallet_flow(), 5);
    assert!(ui.get_wallet_code().is_empty());
    ui.set_wallet_pass(example.into());
    panel.action(ui, store, "submit", "");
    finish(&mut panel);
    assert_eq!(ui.get_wallet_flow(), 6);
    assert_eq!(ui.get_wallet_code().split_whitespace().count(), 12);
    panel.action(ui, store, "lock", "");
    assert!(ui.get_wallet_code().is_empty());
    assert_eq!(ui.get_wallet_flow(), 0);
    panel.action(ui, store, "multi", "");
    assert!(ui.get_multi_exists());
    ui.set_wallet_pass(example.into());
    panel.action(ui, store, "submit", "");
    finish(&mut panel);
    assert_eq!(ui.get_wallet_flow(), 3);
    assert_eq!(ui.get_watch_rows().row_count(), 21);
    panel.action(ui, store, "backup", "");
    assert!(ui.get_wallet_code() == encrypted);
    panel.action(ui, store, "confirm-backup", "");
    panel.action(ui, store, "choose", "eth");
    assert_eq!(ui.get_wallet_flow(), 8);
    assert!(panel.entries().is_empty() && ui.get_watch_address().starts_with("0x"));
    panel.action(ui, store, "enable", "");
    assert_eq!(ui.get_watch_page(), 4);
    assert_eq!(panel.entries().len(), 1);
    assert!(ui.get_watch_qr().size().width > 0);
    panel.action(ui, store, "back", "");
    panel.action(ui, store, "view", "0");
    panel.action(ui, store, "remove", "");
    panel.action(ui, store, "confirm", "");
    assert!(panel.entries().is_empty() && ui.get_multi_exists());
    panel.action(ui, store, "environment", "test");
    panel.action(ui, store, "multi", "");
    assert!(!ui.get_multi_exists() && ui.get_watch_test());
    panel.action(ui, store, "restore", "");
    ui.set_wallet_pass(example.into());
    ui.set_wallet_code(encrypted);
    panel.action(ui, store, "submit", "");
    finish(&mut panel);
    assert!(ui.get_wallet_note().contains("网络不匹配"));
    panel.action(ui, store, "back", "");
    panel.action(ui, store, "back", "");
    panel.action(ui, store, "external-create", "");
    assert_eq!(ui.get_wallet_flow(), 7);
    snap("multi-external");
    panel.action(ui, store, "add", "");
    assert_eq!(ui.get_watch_page(), 2);
    panel.action(ui, store, "back", "");
    panel.action(ui, store, "back", "");
    assert_eq!(ui.get_watch_page(), 0);
    assert_eq!(ui.get_wallet_flow(), 0);
    assert!(ui.get_wallet_code().is_empty() && ui.get_wallet_pass().is_empty());
    ui.window().set_size(LogicalSize::new(951., 669.));
}
