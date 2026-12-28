//! The tools sheet only prepares actions. Money and a non-reversible pause
//! pass through the same guarded, expiring confirmation used by the ticket.
use super::chain::{job, poll, Job};
use super::*;
use crate::{book::now, UtilityView};
use cash::{Catalog, Plan, Way};
use serde::{Deserialize, Serialize};

mod analytics;
mod cash;
mod panel;
#[cfg(test)]
pub(super) mod tests;

const ALERTS: &str = "price-alerts-v1";
const PAUSE: &str = "contract-pause-until";
const CHANGED: &str = "账户或交易品种已变化，请重新打开";
const TIMES: [i64; 4] = [3600, 14400, 86400, 604800];
const DURATIONS: [&str; 4] = ["1 小时", "4 小时", "24 小时", "7 天"];

#[derive(Clone, Serialize, Deserialize)]
struct Alert {
    id: String,
    market: String,
    title: String,
    above: bool,
    price: D,
    hit: Option<(i64, D)>,
}

impl Alert {
    fn trigger(&mut self, key: &str, value: D) -> bool {
        if self.market != key
            || self.hit.is_some()
            || value <= D::ZERO
            || (if self.above {
                value < self.price
            } else {
                value > self.price
            })
        {
            return false;
        }
        self.hit = Some((now(), value));
        true
    }
    fn row(&self) -> Row {
        let sign = if self.above { ">=" } else { "<=" };
        let meta = match self.hit {
            Some((ts, n)) => format!("已触发 · {} · {}", time_label(ts), n.normalize()),
            None => "监测中".into(),
        };
        Row {
            key: self.id.as_str().into(),
            name: format!("{}  {} {}", self.title, sign, self.price.normalize()).into(),
            up: self.hit.is_some(),
            meta: meta.into(),
            ..Default::default()
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Receipt {
    id: String,
    message: String,
    verify: bool,
}

#[derive(Default)]
pub(super) struct Tools {
    alerts: Vec<Alert>,
    until: i64,
    owner: String,
    market: String,
    name: String,
    choice: usize,
    way: Option<Way>,
    read: Job<Catalog>,
    catalog: Catalog,
    from: usize,
    to: Option<usize>,
    picking: i32,
    received: Option<Instant>,
    rows: Vec<Row>,
    receipt: Receipt,
    post: Job<(String, bool)>,
    writing: Option<(String, Receipt)>,
}

pub(super) enum Approval {
    Pause(usize),
    Money {
        owner: String,
        mode: i32,
        plan: Plan,
        deadline: Instant,
    },
    Reviewed {
        owner: String,
        id: String,
    },
}

impl Tools {
    pub(super) fn load(store: &Store) -> Result<Self> {
        Ok(Self {
            alerts: store.get(ALERTS)?.unwrap_or_default(),
            until: store.get(PAUSE)?.unwrap_or_default(),
            ..Self::default()
        })
    }
    pub(super) fn watching(&self, source: usize) -> bool {
        self.alerts.iter().any(|a| {
            a.hit.is_none()
                && a.market.split_once(':').and_then(|(s, _)| s.parse().ok()) == Some(source)
        })
    }
    fn set_catalog(&mut self, c: Catalog) {
        self.catalog = c;
        self.received = Some(Instant::now());
        self.from = 0;
        self.to = None;
        // Never preselect a different asset to repay an outstanding debt.
        self.choose_default();
    }
    fn choose_default(&mut self) {
        let Some(coin) = self.catalog.from.get(self.from) else {
            return;
        };
        self.to = match self.way {
            Some(Way::Convert) => self
                .catalog
                .to
                .iter()
                .position(|v| v.name == "USDT" && v.name != coin.name)
                .or_else(|| self.catalog.to.iter().position(|v| v.name != coin.name)),
            Some(Way::Repay) => self.catalog.to.iter().position(|v| v.name == coin.name),
            _ => None,
        };
    }
    fn remember(&mut self, store: &Store, alerts: Vec<Alert>) -> Result<()> {
        store.set(ALERTS, &alerts)?;
        self.alerts = alerts;
        Ok(())
    }
}

impl Desk {
    pub(super) fn ensure_open_allowed(&self) -> Result<()> {
        ensure!(self.tools.until <= now(), "合约冷静期内禁止开仓");
        Ok(())
    }
    pub(super) fn check_alerts<'a>(
        &mut self,
        ui: &MainWindow,
        ticks: impl IntoIterator<Item = (&'a str, D)>,
    ) {
        if !self.tools.alerts.iter().any(|a| a.hit.is_none()) {
            return;
        }
        let mut next = self.tools.alerts.clone();
        let mut hits = vec![];
        for (key, price) in ticks {
            for a in &mut next {
                if a.trigger(key, price) {
                    hits.push(format!("{} · {}", a.title, price.normalize()));
                }
            }
        }
        if !hits.is_empty() {
            if self.tools.remember(&self.store, next).is_err() {
                self.note(ui, "预警记录保存失败");
                return;
            }
            self.note(ui, format!("价格预警 · {}", hits.join(" / ")));
            if ui.get_trade_tools_open() && ui.get_trade_tool_detail() == "预警" {
                self.render_tool(ui);
            }
        }
    }
    fn wallet_record(owner: &str) -> String {
        format!("trade-tools-receipt-{owner}")
    }

    pub(super) fn pump_tools(&mut self, ui: &MainWindow) {
        let left = (self.tools.until - now()).max(0);
        let tag = if left == 0 {
            String::new()
        } else {
            format!(
                "合约冷静期 · {:02}:{:02}:{:02}",
                left / 3600,
                left % 3600 / 60,
                left % 60
            )
        };
        if ui.get_tool_cooldown() != tag.as_str() {
            ui.set_tool_cooldown(tag.into());
            if ui.get_trade_tool_detail() == "合约冷静期" {
                self.render_tool(ui);
            }
        }
        if let Some(res) = poll(&mut self.tools.post) {
            self.set_busy(ui, false);
            if let Some((owner, mut receipt)) = self.tools.writing.take() {
                let (msg, verify) =
                    res.unwrap_or_else(|_| ("结果未知，请先核对 OKX 记录".into(), true));
                receipt.message = format!("{msg}\n{}", receipt.message);
                receipt.verify = verify;
                let saved = self
                    .store
                    .set(&Self::wallet_record(&owner), &receipt)
                    .is_ok();
                if self.identity().ok().as_deref() == Some(&owner) {
                    self.tools.receipt = receipt;
                    self.account_at = None;
                    self.funds.invalidate();
                    self.sync_at = Instant::now();
                    self.note(
                        ui,
                        if saved {
                            msg
                        } else {
                            "回报保存失败，请核对 OKX 记录".into()
                        },
                    );
                    if ui.get_trade_tools_open() && self.tools.way.is_some() {
                        self.tools.read = None;
                        self.tools.catalog = Catalog::default();
                        self.tools.picking = 0;
                        self.render_tool(ui);
                    }
                }
            }
        }
        if !ui.get_trade_tools_open() || ui.get_trade_tool_detail() != self.tools.name.as_str() {
            self.tools.read = None;
            return;
        }
        if let Some(result) = poll(&mut self.tools.read) {
            if self.identity().ok().as_deref() != Some(&self.tools.owner)
                || self.selected != self.tools.market
            {
                return;
            }
            match result {
                Ok(c) => self.tools.set_catalog(c),
                Err(error) => ui.set_tool_message(error.to_string().into()),
            }
            self.render_tool(ui);
        }
    }

    fn read_cash(&mut self, ui: &MainWindow) -> Result<()> {
        let way = self.tools.way.context("无效操作")?;
        self.tools.read = None;
        self.tools.picking = 0;
        self.tools.received = None;
        self.tools.catalog = Catalog::default();
        self.tools.from = 0;
        self.tools.to = None;
        ui.set_tool_amount("".into());
        if self.tools.receipt.verify || self.tools.writing.is_some() {
            return Ok(());
        }
        match &self.session {
            None => self.tools.set_catalog(Catalog::paper(self, way)),
            Some(session)
                if matches!(session.mode, 2 | 3) || session.mode == 1 && way == Way::Convert =>
            {
                let s = session.clone();
                self.tools.read = job(move || way.read(&s));
            }
            Some(_) => {}
        }
        Ok(())
    }

    fn study(&mut self, ui: &MainWindow) -> Result<()> {
        self.tools.rows.clear();
        let t = self.tick().context("选择交易对")?;
        let bars = analytics::closed(&self.bars, ui.get_period(), now())?;
        self.tools.rows = if self.tools.name == "精选策略" {
            analytics::backtest(bars, self.tools.choice)?
        } else {
            ensure!(t.kind() == Kind::Swap, "请选择永续合约");
            analytics::study(bars, t.volume, t.change)?
        };
        Ok(())
    }

    pub(super) fn refresh_tool_bars(&mut self, ui: &MainWindow) {
        if ui.get_trade_tools_open()
            && ui.get_trade_tool_detail() == self.tools.name.as_str()
            && matches!(self.tools.name.as_str(), "精选策略" | "合约分析")
            && self.tools.market == self.selected
            && self.identity().ok().as_ref() == Some(&self.tools.owner)
        {
            let message = self
                .study(ui)
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            ui.set_tool_message(message.into());
            self.render_tool(ui);
        }
    }

    fn open_tool(&mut self, ui: &MainWindow, name: &str) -> Result<()> {
        ui.set_tool_view(UtilityView::default());
        self.tools.way = None;
        self.tools.receipt = Receipt::default();
        self.tools.owner.clear();
        self.tools.read = None;
        self.tools.rows.clear();
        self.tools.picking = 0;
        self.tools.choice = 0;
        self.tools.name = name.into();
        self.tools.owner = self.identity()?;
        self.tools.market = self.selected.clone();
        self.tools.way = match name {
            "资金划转" if self.session.is_none() && self.book.funding.is_zero() => {
                Some(Way::IntoFunding)
            }
            "资金划转" => Some(Way::IntoTrading),
            "小额兑换" => Some(Way::Convert),
            "一键还债" => Some(Way::Repay),
            "计算器" | "合约冷静期" | "预警" | "合约分析" | "精选策略" => None,
            _ => bail!("未知操作"),
        };
        ui.set_tool_amount("".into());
        ui.set_tool_exit("".into());
        ui.set_tool_entry(
            self.tick()
                .map(|t| t.price.normalize().to_string())
                .unwrap_or_default()
                .into(),
        );
        ui.set_tool_gear(if self.tick().is_some_and(|t| t.kind() == Kind::Swap) {
            ui.get_gear()
        } else {
            "1".into()
        });
        if self.tools.way.is_some() {
            self.tools.receipt = self
                .store
                .get(&Self::wallet_record(&self.tools.owner))?
                .unwrap_or_default();
            self.read_cash(ui)?;
        } else if matches!(name, "合约分析" | "精选策略") {
            self.details_at = Instant::now();
            self.study(ui)?;
        }
        Ok(())
    }

    pub(super) fn tool_action(&mut self, ui: &MainWindow, op: &str, arg: &str) -> Result<()> {
        ensure!(
            ui.get_page() == 1
                && ui.get_trade_tools_open()
                && self.prompt.is_none()
                && ui.get_dialog().is_empty(),
            CHANGED
        );
        ui.set_tool_message("".into());
        let title = ui.get_trade_tool_detail();
        let result = if op == "open" && title == arg {
            self.open_tool(ui, arg)
        } else {
            ensure!(
                title == self.tools.name.as_str()
                    && self.tools.owner == self.identity()?
                    && self.tools.market == self.selected,
                CHANGED
            );
            self.tool_edit(ui, op, arg)
        };
        self.render_tool(ui);
        result
    }
    fn tool_edit(&mut self, ui: &MainWindow, op: &str, arg: &str) -> Result<()> {
        let name = self.tools.name.clone();
        match op {
            "option" => {
                let index = arg.parse::<usize>()?;
                let size = match name.as_str() {
                    "计算器" | "预警" => 2,
                    "合约冷静期" => 4,
                    "精选策略" => 3,
                    _ => 0,
                };
                ensure!(index < size, "无效操作");
                self.tools.choice = index;
                if name == "精选策略" {
                    self.study(ui)?;
                }
                if name == "计算器" {
                    self.tools.rows.clear();
                }
            }
            "refresh" | "reverse" => {
                if op == "reverse" {
                    self.tools.way = Some(match self.tools.way {
                        Some(Way::IntoFunding) => Way::IntoTrading,
                        Some(Way::IntoTrading) => Way::IntoFunding,
                        _ => bail!("无效操作"),
                    });
                }
                self.read_cash(ui)?;
            }
            "pick" => {
                let i = arg.parse::<i32>()?;
                ensure!((0..=2).contains(&i) && self.tools.way.is_some(), "无效操作");
                self.tools.picking = i;
            }
            "select" => {
                let i = arg.parse::<usize>()?;
                match self.tools.picking {
                    1 if i < self.tools.catalog.from.len() => {
                        self.tools.from = i;
                        self.tools.choose_default();
                        ui.set_tool_amount("".into());
                    }
                    2 if i < self.tools.catalog.to.len() => self.tools.to = Some(i),
                    _ => bail!("无效操作"),
                }
                self.tools.picking = 0;
            }
            "max" => {
                let value = self
                    .tools
                    .catalog
                    .from
                    .get(self.tools.from)
                    .and_then(|v| v.amount)
                    .context("无可划转余额")?;
                let scale = if self.session.is_none() { 8 } else { 12 };
                ui.set_tool_amount(value.trunc_with_scale(scale).normalize().to_string().into());
            }
            "remove" if name == "预警" => {
                let mut alerts = self.tools.alerts.clone();
                alerts.retain(|r| r.id != arg);
                self.tools.remember(&self.store, alerts)?;
            }
            "apply" if self.tools.picking == 0 => match name.as_str() {
                "计算器" => {
                    self.tools.rows.clear();
                    self.tools.rows = analytics::calculator(
                        self.tools.choice == 0,
                        &ui.get_tool_entry(),
                        &ui.get_tool_exit(),
                        &ui.get_tool_amount(),
                        &ui.get_tool_gear(),
                    )?;
                }
                "预警" => self.add_alert(ui)?,
                "精选策略" | "合约分析" => {
                    self.refresh_at = Instant::now();
                    self.details_at = Instant::now();
                    self.study(ui)?;
                }
                "合约冷静期" => {
                    self.ensure_open_allowed()?;
                    let i = self.tools.choice;
                    let warning = "本机所有账户禁止新增合约开仓。手动、AI、远程均生效，期间无法提前解除。已有挂单仍可能成交，可撤单或平仓。";
                    self.review_utility(
                        ui,
                        Approval::Pause(i),
                        "开启合约冷静期",
                        format!("{}\n{warning}", DURATIONS[i]),
                    )?;
                }
                _ => self.review_money(ui)?,
            },
            _ => bail!("无效操作"),
        }
        Ok(())
    }

    fn add_alert(&mut self, ui: &MainWindow) -> Result<()> {
        let t = self.current(&self.selected)?;
        let price = number(&ui.get_tool_amount())?;
        let above = self.tools.choice == 0;
        ensure!(
            if above {
                price > t.price
            } else {
                price < t.price
            },
            "向上预警须高于最新价，向下预警须低于最新价"
        );
        let mut alerts = self.tools.alerts.clone();
        ensure!(
            !alerts.iter().any(|a| a.hit.is_none()
                && a.price == price
                && a.market == self.selected
                && a.above == above),
            "已有相同预警"
        );
        if alerts.len() >= 32 {
            let index = alerts
                .iter()
                .rposition(|a| a.hit.is_some())
                .context("最多设置 32 条预警")?;
            alerts.remove(index);
        }
        alerts.insert(
            0,
            Alert {
                id: chrono::Utc::now().timestamp_micros().to_string(),
                title: format!("{} · {}", SOURCES[t.source], t.label),
                market: t.key.clone(),
                above,
                price,
                hit: None,
            },
        );
        self.tools.remember(&self.store, alerts)?;
        ui.set_tool_amount("".into());
        self.refresh_at = Instant::now();
        Ok(())
    }
}
