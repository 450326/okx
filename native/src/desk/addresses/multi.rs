//! The public address book never holds keys. Selection and backup are separate
//! from the Solana swap signer and are available only in the local wallet UI.
use super::*;
use crate::chain::multi::{self, Account};
use crate::desk::chain::{job, poll, Job};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

enum Reply {
    Open(Account, bool),
    Words(Zeroizing<String>),
}

#[derive(Default)]
pub(super) struct Session {
    job: Job<Reply>,
    account: Option<Account>,
    expires: Option<Instant>,
    selection: Option<Entry>,
}

const CREATE: i32 = 1;
const RESTORE: i32 = 2;
const NETWORKS_PAGE: i32 = 3;
const BACKUP: i32 = 4;
const AUTHORIZE: i32 = 5;
const WORDS: i32 = 6;
const EXTERNAL: i32 = 7;
const PREVIEW: i32 = 8;

fn reset_fields(ui: &MainWindow) {
    ui.set_wallet_pass("".into());
    ui.set_wallet_repeat("".into());
    ui.set_wallet_code("".into());
    ui.set_wallet_busy(false);
    ui.set_wallet_note("".into());
}

impl Panel {
    pub(in crate::desk) fn lock_wallet(&mut self, ui: &MainWindow) {
        // Drop the receiver too, so a password job cannot reveal words after suspension.
        let _ = self.show_flow(ui, 0);
    }
    fn show_flow(&mut self, ui: &MainWindow, page: i32) -> Result<()> {
        self.session.job = None;
        self.session.expires = None;
        reset_fields(ui);
        ui.set_wallet_flow(page);
        if page != PREVIEW {
            self.session.selection = None;
        }
        match page {
            0 => {
                self.session = Session::default();
                self.page(ui, 1)?;
            }
            NETWORKS_PAGE => {
                let account = self.session.account.as_ref().context("请重新打开钱包")?;
                let rows = account
                    .addresses
                    .iter()
                    .map(|(entry, path)| {
                        let n = network_by_id(&entry.net)?;
                        Ok(Row {
                            key: n.id.into(),
                            name: n.label.into(),
                            meta: (*path).into(),
                            value: super::super::chain::short(&entry.address).into(),
                            ..Default::default()
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                ui.set_watch_rows(model(rows));
            }
            BACKUP => {
                let account = self.session.account.as_ref().context("请重新打开钱包")?;
                ui.set_wallet_code(account.backup.as_str().into());
            }
            WORDS => self.session.expires = Some(Instant::now() + Duration::from_secs(60)),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn flow_action(
        &mut self,
        ui: &MainWindow,
        store: &Store,
        op: &str,
        arg: &str,
    ) -> Result<()> {
        let page = ui.get_wallet_flow();
        if op == "lock" {
            self.lock_wallet(ui);
            return Ok(());
        }
        if op == "back" {
            let to = match page {
                RESTORE => CREATE,
                BACKUP | PREVIEW => NETWORKS_PAGE,
                WORDS | AUTHORIZE => BACKUP,
                _ => 0,
            };
            return self.show_flow(ui, to);
        }
        ensure!(self.session.job.is_none(), "请稍候");
        let test = self.testing;
        match (page, op) {
            (0, "multi" | "external-create") if ui.get_watch_page() == 1 => {
                self.session = Session::default();
                let exists = multi::saved(store, test)?.is_some();
                ui.set_multi_exists(exists);
                self.show_flow(ui, if op == "multi" { CREATE } else { EXTERNAL })
            }
            (CREATE, "restore") if !ui.get_multi_exists() => self.show_flow(ui, RESTORE),
            (CREATE | RESTORE | AUTHORIZE, "submit") => {
                let pass = Zeroizing::new(ui.get_wallet_pass().to_string());
                let matches = ui.get_wallet_repeat() == ui.get_wallet_pass();
                let code = Zeroizing::new(ui.get_wallet_code().to_string());
                reset_fields(ui);
                ensure!(!pass.is_empty(), "请输入钱包密码");
                let existing = multi::saved(store, test)?;
                self.session.job = match (page, existing) {
                    (AUTHORIZE, Some(data)) if self.session.account.is_some() => {
                        job(move || Account::words(test, &data, &pass).map(Reply::Words))
                    }
                    (CREATE, Some(data)) if ui.get_multi_exists() => job(move || {
                        Account::open(test, &data, &pass).map(|a| Reply::Open(a, false))
                    }),
                    (CREATE, None) if !ui.get_multi_exists() => {
                        ensure!(matches, "两次密码不一致");
                        job(move || Account::create(test, &pass).map(|a| Reply::Open(a, true)))
                    }
                    (RESTORE, None) => {
                        job(move || Account::open(test, &code, &pass).map(|a| Reply::Open(a, true)))
                    }
                    _ => bail!("已有钱包或存储失败，未覆盖"),
                };
                ui.set_wallet_busy(true);
                Ok(())
            }
            (NETWORKS_PAGE, "backup") => self.show_flow(ui, BACKUP),
            (BACKUP, "confirm-backup") => self.show_flow(ui, NETWORKS_PAGE),
            (BACKUP, "reveal") => self.show_flow(ui, AUTHORIZE),
            (NETWORKS_PAGE, "choose") => {
                let (entry, path) = self
                    .session
                    .account
                    .as_ref()
                    .context("请重新打开钱包")?
                    .addresses
                    .iter()
                    .find(|(e, _)| e.net == arg)
                    .context("请确认网络")?;
                ensure!(entry.is_test() == test, "请确认网络");
                ui.set_watch_name(network_by_id(arg)?.label.into());
                ui.set_watch_address(entry.address.as_str().into());
                ui.set_watch_net((*path).into());
                self.session.selection = Some(entry.clone());
                self.show_flow(ui, PREVIEW)
            }
            (PREVIEW, "enable") => {
                let entry = self.session.selection.clone().context("请确认网络")?;
                entry.check()?;
                ensure!(entry.is_test() == test, "请确认网络");
                let index = if let Some(i) = self.entries().iter().position(|e| e.same(&entry)) {
                    i
                } else {
                    ensure!(self.entries().len() < LIMIT, "最多保存 32 个地址");
                    let mut next = self.entries().to_vec();
                    next.push(entry);
                    self.save(store, next)?;
                    self.entries().len() - 1
                };
                self.show_flow(ui, 0)?;
                self.selected = Some(index);
                self.page(ui, 4)
            }
            (EXTERNAL, "provider") => {
                let url = match arg {
                    "trust" => "https://trustwallet.com/download",
                    "phantom" => "https://phantom.com/download/",
                    "ton" => "https://tonkeeper.com/",
                    "xmr" => "https://www.getmonero.org/downloads/",
                    "zec" => "https://z.cash/wallets/",
                    _ => bail!("不支持的网络"),
                };
                crate::news::open_link(url)
            }
            (EXTERNAL, "add") => {
                self.show_flow(ui, 0)?;
                self.page(ui, 2)
            }
            _ => bail!("请重新打开钱包"),
        }
    }
    pub(super) fn pump_flow(&mut self, ui: &MainWindow, store: &Store) {
        if self.session.expires.is_some_and(|t| Instant::now() >= t) {
            let _ = self.show_flow(ui, BACKUP);
        }
        let Some(reply) = poll(&mut self.session.job) else {
            return;
        };
        ui.set_wallet_busy(false);
        let result = reply.and_then(|reply| match (ui.get_wallet_flow(), reply) {
            (CREATE | RESTORE, Reply::Open(account, install)) => {
                if install {
                    account.install(store)?;
                    ui.set_multi_exists(true);
                }
                self.session.account = Some(account);
                self.show_flow(ui, if install { BACKUP } else { NETWORKS_PAGE })
            }
            (AUTHORIZE, Reply::Words(words)) => {
                self.show_flow(ui, WORDS)?;
                ui.set_wallet_code(words.as_str().into());
                Ok(())
            }
            _ => bail!("操作已取消"),
        });
        if let Err(e) = result {
            ui.set_wallet_note(e.to_string().into())
        }
    }
}
