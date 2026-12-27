//! Local wallet approval is reachable only from the manual swap ticket.
use super::*;
use zeroize::Zeroizing;

pub(super) enum Response {
    Installed(Vault),
    Backup(String),
    Signed(Vec<u8>),
}

impl Panel {
    pub(super) fn local_owner(&self) -> String {
        self.vault.as_ref().map(Vault::owner).unwrap_or_default()
    }
    pub(in crate::desk) fn owners(&self) -> (&str, String, bool) {
        (&self.external, self.local_owner(), self.vault_bad)
    }
    fn clear_secrets(ui: &MainWindow) {
        ui.set_wallet_pass("".into());
        ui.set_wallet_repeat("".into());
        ui.set_wallet_code("".into());
    }
    pub(super) fn sheet(&mut self, ui: &MainWindow, page: i32) {
        self.unlock = None;
        Self::clear_secrets(ui);
        ui.set_wallet_busy(false);
        ui.set_wallet_note("".into());
        ui.set_wallet_page(page);
        ui.set_wallet_qr(if page == 1 && self.vault.is_some() {
            crate::remote::link::pair::qr(&self.local_owner()).unwrap_or_default()
        } else {
            Default::default()
        });
    }
    pub(in crate::desk) fn wallet_action(&mut self, ui: &MainWindow, op: &str) {
        if let Err(e) = self.manage(ui, op) {
            if ui.get_wallet_page() > 0 {
                ui.set_wallet_note(e.to_string().into())
            } else {
                ui.set_funds_message(e.to_string().into())
            }
        }
        self.render(ui);
    }
    fn manage(&mut self, ui: &MainWindow, op: &str) -> Result<()> {
        let page = ui.get_wallet_page();
        if op == "back" {
            self.sheet(ui, if (2..=5).contains(&page) { 1 } else { 0 });
            return Ok(());
        }
        ensure!(self.unlock.is_none(), "请稍候");
        match (page, op) {
            (0, "open") if ui.get_funds_open() => self.sheet(ui, 1),
            (0, "external") if ui.get_funds_open() && !ui.get_chain_open() => {
                ui.set_funds_message("".into());
                self.invalidate();
                if self.external.is_empty() && !ui.get_chain_info().waiting {
                    self.wallet.start("", &[])?;
                } else {
                    self.external.clear();
                    self.wallet = Default::default();
                }
            }
            (1, "create" | "restore") if self.vault.is_none() && !self.vault_bad => {
                self.sheet(ui, if op == "create" { 2 } else { 3 })
            }
            (1, "backup") if self.vault.is_some() => self.sheet(ui, 4),
            (2..=4 | 6, "submit") => {
                let pass = Zeroizing::new(ui.get_wallet_pass().to_string());
                let matched = ui.get_wallet_pass() == ui.get_wallet_repeat();
                let code = ui.get_wallet_code().to_string();
                Self::clear_secrets(ui);
                ensure!(!pass.is_empty(), "请输入钱包密码");
                self.unlock = match page {
                    2 => {
                        ensure!(matched, "两次密码不一致");
                        job(move || Vault::create(&pass).map(Response::Installed))
                    }
                    3 => job(move || Vault::restore(&code, &pass).map(Response::Installed)),
                    4 => {
                        let v = self.vault.clone().context("请先创建钱包")?;
                        job(move || v.backup(&pass).map(Response::Backup))
                    }
                    _ => {
                        let v = self.vault.clone().context("请先创建钱包")?;
                        let q = self.quote.clone().context("请重新报价")?;
                        ensure!(
                            ui.get_chain_open()
                                && self.info.venue == 1
                                && self.status.is_none()
                                && self.intent(ui)? == q.intent
                                && ui.get_chain_amount() == self.info.quoted,
                            "请核对账户并重新报价"
                        );
                        job(move || v.sign(&pass, &q).map(Response::Signed))
                    }
                };
                ui.set_wallet_busy(true);
                ui.set_wallet_note("".into());
            }
            _ => bail!("请重新打开钱包"),
        }
        Ok(())
    }
    pub(super) fn pump_local(&mut self, ui: &MainWindow, store: &Store) -> bool {
        let Some(result) = poll(&mut self.unlock) else {
            return false;
        };
        ui.set_wallet_busy(false);
        let result = result.and_then(|reply| match (ui.get_wallet_page(), reply) {
            (2 | 3, Response::Installed(v)) => {
                v.install(store)?;
                self.vault = Some(v);
                if self.info.venue == 1 && ui.get_chain_open() {
                    self.invalidate();
                    self.owner = self.local_owner();
                    self.load_balance();
                }
                self.sheet(ui, 1);
                ui.set_wallet_note("钱包已保存，请先备份".into());
                Ok(())
            }
            (4, Response::Backup(code)) => {
                self.sheet(ui, 5);
                ui.set_wallet_qr(crate::remote::link::pair::qr(&code).unwrap_or_default());
                ui.set_wallet_code(code.into());
                Ok(())
            }
            (6, Response::Signed(bytes)) if ui.get_chain_open() && self.info.venue == 1 => {
                self.sheet(ui, 0);
                self.receive(ui, store, Reply::Signed(bytes))
            }
            _ => bail!("操作已取消"),
        });
        if let Err(e) = result {
            if ui.get_wallet_page() != 0 {
                ui.set_wallet_note(e.to_string().into());
            } else {
                self.invalidate();
                self.note(&e.to_string(), true);
            }
        }
        true
    }
}
