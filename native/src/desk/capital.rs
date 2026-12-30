//! Edit the local paper ledger without changing wallets, live balances or open trades.
use super::*;

#[derive(PartialEq)]
pub(super) struct Adjustment {
    identity: String,
    total: D,
    balance: D,
    funding: D,
    sequence: u64,
    events: usize,
}

impl Desk {
    pub(super) fn clear_capital(ui: &MainWindow) {
        ui.set_paper_edit(false);
        ui.set_paper_amount("".into());
    }
    fn capital_request(&self, ui: &MainWindow) -> Result<Adjustment> {
        ensure!(
            self.session.is_none() && ui.get_mode() == 0,
            "请先回到本地模拟"
        );
        ensure!(
            ui.get_page() == 4 && ui.get_paper_edit() && ui.get_pad_target().is_empty(),
            "请先完成输入"
        );
        self.personal.can_write()?;
        Ok(Adjustment {
            identity: self.identity()?,
            total: Book::parse_capital(&ui.get_paper_amount())?,
            balance: self.book.balance,
            funding: self.book.funding,
            sequence: self.book.sequence,
            events: self.book.history.len(),
        })
    }
    pub(super) fn review_capital(&mut self, ui: &MainWindow) -> Result<()> {
        let change = self.capital_request(ui)?;
        let mut preview = self.book.clone();
        preview.adjust_capital(change.total)?;
        ui.invoke_finish_edit();
        ui.set_dialog("调整模拟总余额".into());
        ui.set_details(format!(
            "当前总余额    {} USDT\n调整后总余额    {} USDT\n资金账户    {} USDT\n预计交易可用    {} USDT\n\n保留持仓、委托和历史记录。下次重置也使用新金额。",
            fmt(self.book.total_balance(),8), change.total, change.funding, fmt(preview.free(),8)
        ).into());
        ui.set_confirm_label("确认调整".into());
        self.start_confirmation(ui, 30, false);
        self.prompt = Some(Prompt::Capital(Box::new(change)));
        Ok(())
    }
    pub(super) fn apply_capital(&mut self, ui: &MainWindow, change: Adjustment) -> Result<()> {
        ensure!(
            self.capital_request(ui)? == change,
            "账本已变化，请重新核对"
        );
        let mut next = self.book.clone();
        // Check the current exposure again, including any new unrealized cross loss.
        next.adjust_capital(change.total)?;
        Store::check_book(&next)?;
        self.persist(next)?;
        Self::clear_capital(ui);
        self.clear_share_swap(ui);
        self.note(ui, "已调整本地模拟余额");
        Ok(())
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
pub(super) fn exercise(d: &mut Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::{ComponentHandle, LogicalSize};
    let old = d.book.clone();
    let page = ui.get_page();
    d.action(ui, "page", "4").unwrap();
    ui.invoke_open_settings(crate::SettingsPage::Account);
    ui.window().set_size(LogicalSize::new(390., 844.));
    slint::platform::update_timers_and_animations();
    assert_eq!(ui.get_paper_total(), "10000");
    ui.set_paper_edit(true);
    ui.set_pad_target("paper-amount".into());
    ui.set_draft("25000.25".into());
    ui.invoke_pad_key("done".into());
    snap("ashare-capital");
    ui.window().set_size(LogicalSize::new(320., 640.));
    snap("ashare-capital-small");
    ui.set_desktop(true);
    ui.window().set_size(LogicalSize::new(1320., 820.));
    snap("ashare-capital-desktop");
    ui.set_desktop(false);
    ui.window().set_size(LogicalSize::new(390., 844.));
    d.action(ui, "paper-adjust", "").unwrap();
    assert!(ui.get_details().contains("25000.25"));
    assert_eq!(d.book.balance, old.balance);
    snap("ashare-capital-confirm");
    d.action(ui, "dismiss", "").unwrap();
    assert_eq!(d.book.balance, old.balance);
    d.action(ui, "paper-adjust", "").unwrap();
    ui.set_mode(2);
    assert!(d.action(ui, "confirm", "").is_err());
    assert!(d.action(ui, "paper-adjust", "").is_err());
    ui.set_mode(0);
    d.action(ui, "paper-adjust", "").unwrap();
    ui.set_paper_amount("99".into());
    assert!(d.action(ui, "confirm", "").is_err());
    assert_eq!(d.book.balance, old.balance);
    ui.set_paper_amount("25000.25".into());
    d.action(ui, "paper-adjust", "").unwrap();
    d.action(ui, "confirm", "").unwrap();
    assert_eq!(ui.get_paper_total(), "25000.25");
    assert_eq!(d.book.free(), D::new(2500025, 2));
    let loaded = d.store.get::<Book>("book").unwrap().unwrap();
    assert_eq!(loaded.reset_book().balance, d.book.balance);
    assert!(d.history_detail("0:1").unwrap().contains("25000.25"));
    assert!(d.action(ui, "confirm", "").is_err());
    d.action(ui, "reset", "").unwrap();
    assert!(ui.get_details().contains("25000.25"));
    d.action(ui, "dismiss", "").unwrap();
    d.book = old;
    d.store.set("book", &d.book).unwrap();
    d.action(ui, "page", &page.to_string()).unwrap();
    ui.set_flash("".into());
}
