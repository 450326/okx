//! Manual position actions. Never interpret a blank size as a request to liquidate.
use super::*;

const CHANGED: &str = "账户或持仓已变化，请重新核对";
const TIMEOUT: &str = "确认超时，请重新核对订单";
const PAUSE: Duration = Duration::from_millis(800);

#[derive(Clone, PartialEq)]
struct Target {
    account: String,
    mode: i32,
    position: crate::session::Exposure,
    isolated: bool,
}

#[derive(Clone)]
pub(super) struct Draft {
    target: Target,
    summary: String,
    unit: String,
    margin: bool,
    // Only a reviewed, immutable value can be submitted. The editable UI is
    // never read again once the review page has been opened.
    reviewed: Option<D>,
}

impl Draft {
    pub(super) fn editing(&self) -> bool {
        self.reviewed.is_none()
    }

    pub(super) fn id(&self) -> &str {
        &self.target.position.id
    }

    pub(super) fn validate(&self, desk: &Desk, ui: &MainWindow) -> Result<()> {
        ensure!(self.target == desk.position_target(ui, self.id())?, CHANGED);
        Ok(())
    }

    fn limit(&self, desk: &Desk) -> D {
        if !self.margin {
            self.target.position.qty
        } else if desk.session.is_some() {
            desk.account.available
        } else {
            desk.book.free()
        }
    }

    fn check(&self, desk: &Desk, amount: D) -> Result<()> {
        if self.margin {
            ensure!(
                self.target.isolated && self.target.mode < 2,
                "仅逐仓合约支持追加"
            );
            ensure!(
                amount > D::ZERO && amount <= self.limit(desk),
                "保证金金额超出可用范围"
            );
        } else {
            ensure!(
                share::underlying(&self.target.position.market).is_none()
                    || amount.fract().is_zero(),
                "合约数量须为整张"
            );
            ensure!(
                amount > D::ZERO && amount <= self.target.position.qty,
                "超出可平数量"
            );
        }
        Ok(())
    }

    fn edit(&mut self, desk: &Desk, ui: &MainWindow, margin: bool) -> Result<()> {
        ensure!(!margin || self.target.isolated, "仅逐仓合约支持追加");
        self.reviewed = None;
        self.margin = margin;
        ui.set_dialog(
            if margin {
                "追加逐仓保证金"
            } else {
                "市价平仓"
            }
            .into(),
        );
        ui.set_details(self.summary.as_str().into());
        ui.set_position_unit(if margin { "USDT" } else { &self.unit }.into());
        ui.set_position_max(self.limit(desk).normalize().to_string().into());
        ui.set_margin_edit(margin);
        ui.set_need_amount(true);
        ui.set_position_review(false);
        ui.set_amount("".into());
        ui.set_position_error("".into());
        ui.set_confirm_label(
            if margin {
                "核对追加"
            } else {
                "核对平仓"
            }
            .into(),
        );
        Ok(())
    }
}

impl Desk {
    pub(super) fn start_confirmation(&mut self, ui: &MainWindow, seconds: i32, guarded: bool) {
        self.confirm_at = Instant::now();
        ui.set_dialog_seconds(seconds);
        if guarded {
            self.guard_confirmation(ui);
        }
    }

    pub(super) fn guard_confirmation(&mut self, ui: &MainWindow) {
        self.confirm_after = Instant::now() + PAUSE;
        ui.set_guarded(true);
    }

    pub(super) fn clear_dialog(&mut self, ui: &MainWindow) {
        self.confirm_after = Instant::now();
        ui.set_dialog("".into());
        ui.set_guarded(false);
        ui.set_dialog_seconds(0);
        ui.set_confirm_label("".into());
        ui.set_risk(false);
        ui.set_final_risk(false);
        ui.set_need_amount(false);
        ui.set_can_add(false);
        ui.set_can_edit_stops(false);
        ui.set_editing_stops(false);
        ui.set_margin_edit(false);
        ui.set_position_review(false);
        ui.set_position_error("".into());
        ui.set_amount("".into());
        ui.set_position_max("".into());
        ui.set_position_unit("".into());
    }

    pub(super) fn dismiss_prompt(&mut self, ui: &MainWindow) {
        self.prompt = None;
        self.clear_dialog(ui);
        ui.set_details("".into());
        ui.set_edit_tp("".into());
        ui.set_edit_sl("".into());
        ui.set_ai_verifying(false);
        ui.set_ai_pass("".into());
        ui.set_pad_target("".into());
        ui.set_draft("".into());
        ui.invoke_finish_edit();
    }

    // Recompute from the monotonic clock. A paused UI timer cannot extend a quote.
    pub(super) fn refresh_confirmation(&mut self, ui: &MainWindow) -> bool {
        let ttl = match self.prompt {
            Some(Prompt::Share(_)) => crate::chain::swap::TTL,
            Some(
                Prompt::Position(_)
                | Prompt::Listed(_)
                | Prompt::Capital(_)
                | Prompt::Risk(_)
                | Prompt::Entry(_)
                | Prompt::Cancel { .. }
                | Prompt::Utility(_),
            ) => 30,
            Some(Prompt::EditStops(_)) => 120,
            _ => return true,
        };
        let elapsed = self.confirm_at.elapsed().as_secs();
        if elapsed >= ttl {
            self.dismiss_prompt(ui);
            self.note(ui, TIMEOUT);
            return false;
        }
        ui.set_dialog_seconds((ttl - elapsed) as i32);
        true
    }

    fn position_target(&self, ui: &MainWindow, key: &str) -> Result<Target> {
        let mode = self.session.as_ref().map_or(0, |s| s.mode);
        ensure!(ui.get_mode() == mode && !key.is_empty(), CHANGED);
        let (position, isolated) = if let Some(session) = &self.session {
            ensure!(
                session.can_trade() && !session.expired(),
                "请重新核对账户权限"
            );
            ensure!(
                self.account_at.is_some_and(|t| t.elapsed().as_secs() < 60),
                "请先刷新并确认账户状态"
            );
            let mut matches = self.account.exposure.iter().filter(|e| e.id == key);
            let position = matches.next().context(CHANGED)?.clone();
            ensure!(matches.next().is_none() && position.qty > D::ZERO, CHANGED);
            (position, mode == 1 && self.account.isolated.contains(key))
        } else {
            self.personal.can_write()?;
            let p = self
                .book
                .positions
                .iter()
                .find(|p| p.order.id.to_string() == key)
                .context(CHANGED)?;
            let o = &p.order;
            (
                crate::session::Exposure {
                    id: key.into(),
                    market: o.market.clone(),
                    long: o.long,
                    qty: o.qty,
                },
                o.kind == Kind::Swap && !o.cross,
            )
        };
        Ok(Target {
            account: self.identity()?,
            mode,
            position,
            isolated,
        })
    }

    pub(super) fn open_position(&mut self, ui: &MainWindow, item: Item, stops: bool) -> Result<()> {
        let target = self.position_target(ui, &item.id)?;
        let unit = if target.mode >= 2 || share::underlying(&target.position.market).is_some() {
            "张"
        } else if self
            .find(&target.position.market)
            .is_some_and(|t| t.kind() == Kind::Event)
        {
            "份"
        } else {
            item.title
                .split(['/', '-'])
                .next()
                .filter(|u| !u.is_empty() && !u.contains(':'))
                .unwrap_or("币")
        };
        let mut draft = Draft {
            summary: format!(
                "{} · {}\n{}    {}",
                ui.get_scope(),
                item.title,
                item.caption,
                item.detail
            ),
            unit: unit.to_string(),
            target,
            margin: false,
            reviewed: None,
        };
        ui.set_can_add(draft.target.isolated);
        ui.set_can_edit_stops(stops && draft.target.mode < 2);
        draft.edit(self, ui, false)?;
        self.prompt = Some(Prompt::Position(draft));
        self.start_confirmation(ui, 30, false);
        Ok(())
    }

    pub(super) fn position_action(&mut self, ui: &MainWindow, action: &str) -> Result<()> {
        let Some(Prompt::Position(draft)) = &self.prompt else {
            bail!("请重新确认操作");
        };
        if let Err(error) = draft.validate(self, ui) {
            self.dismiss_prompt(ui);
            return Err(error);
        }
        let mut draft = draft.clone();
        if action == "position-revise" {
            let amount = draft.reviewed.context("请重新确认操作")?;
            draft.edit(self, ui, draft.margin)?;
            ui.set_amount(amount.normalize().to_string().into());
            ui.set_guarded(false);
            self.confirm_after = Instant::now();
            self.prompt = Some(Prompt::Position(draft));
            return Ok(());
        }
        ensure!(draft.editing(), "请重新确认操作");
        match action {
            "position-all" => {
                ensure!(!draft.margin, "请输入追加金额");
                ui.set_amount(draft.target.position.qty.normalize().to_string().into());
            }
            "position-margin" | "position-close" => {
                draft.edit(self, ui, action == "position-margin")?;
            }
            "confirm" => {
                let parsed = number(&ui.get_amount()).and_then(|v| draft.check(self, v).map(|_| v));
                let amount = match parsed {
                    Ok(value) => value,
                    Err(err) => {
                        ui.set_position_error(err.to_string().into());
                        return Err(err);
                    }
                };
                draft.reviewed = Some(amount);
                let remaining = draft.limit(self) - amount;
                let (title, label) = if draft.margin {
                    ("核对追加", "确认追加")
                } else if remaining.is_zero() {
                    ("全部平仓", "确认全平")
                } else {
                    ("核对平仓", "确认平仓")
                };
                ui.set_need_amount(false);
                ui.set_position_review(true);
                ui.set_dialog(title.into());
                ui.set_confirm_label(label.into());
                ui.set_amount(amount.normalize().to_string().into());
                ui.set_position_max(remaining.normalize().to_string().into());
                self.guard_confirmation(ui);
            }
            _ => bail!("未知操作"),
        }
        self.prompt = Some(Prompt::Position(draft));
        Ok(())
    }

    pub(super) fn submit_position(&mut self, ui: &MainWindow, draft: Draft) -> Result<()> {
        draft.validate(self, ui)?;
        let value = draft.reviewed.context("请重新确认操作")?;
        draft.check(self, value)?;
        let id = draft.target.position.id;
        self.execute(
            ui,
            if draft.margin {
                Operation::Margin(id, value)
            } else {
                Operation::Close(id, Some(value))
            },
        )
    }
}

#[cfg(test)]
pub(super) fn exercise(d: &mut Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::{ComponentHandle, LogicalSize};
    let saved = d.book.clone();
    let pos = &saved.positions[0];
    let open = |d: &mut Desk| d.manage(ui, &pos.order.id.to_string(), true).unwrap();
    let confirm = |d: &mut Desk| d.action(ui, "confirm", "");
    let ready = |d: &mut Desk| {
        d.confirm_after = Instant::now();
        confirm(d)
    };
    open(d);
    assert_eq!(ui.get_position_unit(), "BTC");
    assert!(ui.get_can_add());
    for input in ["", " ", "0", "-0.1", "0.1001", "abc"] {
        ui.set_amount(input.into());
        assert!(confirm(d).is_err() && !ui.get_position_review());
        assert_eq!(d.book.positions[0].order.qty, pos.order.qty);
    }
    assert!(d.action(ui, "add", "").is_err());
    ui.set_amount("0.02".into());
    d.action(ui, "position-margin", "").unwrap();
    assert!(ui.get_amount().is_empty() && ui.get_margin_edit());
    assert_eq!(ui.get_position_unit(), "USDT");
    assert!(d.action(ui, "position-all", "").is_err());
    ui.set_amount("99999".into());
    assert!(confirm(d).is_err());
    ui.set_amount("3".into());
    confirm(d).unwrap();
    assert_eq!(d.book.positions[0].margin, pos.margin);
    assert!(ui.get_position_review());
    assert!(d.action(ui, "edit-stops", "").is_err());
    d.confirm_after = Instant::now() + PAUSE;
    assert!(confirm(d).is_err());
    snap("margin-review");
    ui.set_amount("50".into());
    ready(d).unwrap();
    assert_eq!(d.book.positions[0].margin, pos.margin + D::from(3));
    assert!(confirm(d).is_err());
    open(d);
    ui.set_amount("0.02".into());
    for (w, h) in [(320., 568.), (640., 300.), (951., 669.), (390., 844.)] {
        ui.window().set_size(LogicalSize::new(w, h));
        ui.set_right_inset(if w == 951. { 84. } else { 0. });
        snap("position-size");
        assert_eq!(ui.get_amount(), "0.02");
    }
    ui.set_pad_target("amount".into());
    ui.set_draft("0.8".into());
    snap("close-pad");
    assert!(confirm(d).is_err());
    ui.invoke_navigate_back();
    assert!(ui.get_pad_target().is_empty() && ui.get_need_amount());
    confirm(d).unwrap();
    assert_eq!(ui.get_position_max(), "0.08");
    snap("close-review");
    ui.set_light(true);
    ui.window().set_size(LogicalSize::new(320., 568.));
    for lang in 1..=3 {
        ui.set_language(lang);
        snap(&format!("review-light-{lang}"));
    }
    ui.set_light(false);
    ui.set_language(0);
    ui.window().set_size(LogicalSize::new(390., 844.));
    let clicked = Rc::new(std::cell::RefCell::new(SharedString::default()));
    let on_back = clicked.clone();
    ui.on_action(move |op, _| *on_back.borrow_mut() = op);
    ui.invoke_navigate_back();
    assert_eq!(*clicked.borrow(), "position-revise");
    ui.on_action(|_, _| {});
    let first = d.confirm_at;
    d.action(ui, "position-revise", "").unwrap();
    assert_eq!(first, d.confirm_at);
    assert_eq!(ui.get_amount(), "0.02");
    assert!(!ui.get_position_review() && ui.get_need_amount());
    confirm(d).unwrap();
    d.book.positions[0].order.qty = D::new(8, 2);
    assert!(ready(d).is_err());
    assert_eq!(d.book.positions[0].order.qty, D::new(8, 2));
    d.book = saved.clone();
    open(d);
    d.action(ui, "position-all", "").unwrap();
    assert_eq!(ui.get_amount(), "0.1");
    confirm(d).unwrap();
    assert_eq!(ui.get_confirm_label(), "确认全平");
    ui.set_mode(3);
    assert!(ready(d).is_err());
    ui.set_mode(0);
    assert_eq!(d.book.positions.len(), 1);
    open(d);
    ui.set_amount("0.02".into());
    confirm(d).unwrap();
    ui.set_amount("0.1".into());
    d.received.insert(0, Instant::now());
    ready(d).unwrap();
    assert_eq!(d.book.positions[0].order.qty, D::new(8, 2));
    open(d);
    ui.set_pad_target("amount".into());
    ui.set_draft("0.05".into());
    d.confirm_at -= Duration::from_secs(31);
    assert!(!d.refresh_confirmation(ui));
    assert!(
        ui.get_dialog().is_empty() && ui.get_draft().is_empty() && ui.get_pad_target().is_empty()
    );
    assert!(confirm(d).is_err());
    open(d);
    d.action(ui, "position-all", "").unwrap();
    confirm(d).unwrap();
    ui.set_login_mode(3);
    ui.set_login("example-api".into());
    ui.set_secret("example-secret".into());
    ui.set_code("private".into());
    ui.set_ai_key("private".into());
    ui.set_personal_pass("private".into());
    ui.set_rc_show_code(true);
    let quantity = ui.get_quantity();
    d.action(ui, "suspend", "").unwrap();
    assert!(ui.get_login().is_empty() && ui.get_secret().is_empty() && ui.get_code().is_empty());
    assert!(
        ui.get_ai_key().is_empty() && ui.get_personal_pass().is_empty() && !ui.get_rc_show_code()
    );
    assert!(ui.get_dialog().is_empty() && confirm(d).is_err());
    assert_eq!(ui.get_quantity(), quantity);
    ui.set_login_mode(1);
    d.book.positions[0].order.cross = true;
    open(d);
    assert!(!ui.get_can_add());
    assert!(d.action(ui, "position-margin", "").is_err());
    d.action(ui, "position-all", "").unwrap();
    confirm(d).unwrap();
    ready(d).unwrap();
    assert!(d.book.positions.is_empty());
    d.persist(saved).unwrap();
    ui.set_flash("".into());
    d.received.insert(0, Instant::now());
}
