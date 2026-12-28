use super::*;

impl Desk {
    pub(super) fn render_tool(&self, ui: &MainWindow) {
        let t = &self.tools;
        let mut v = UtilityView {
            choice: t.choice as i32,
            picking: t.picking,
            reading: t.read.is_some(),
            ..Default::default()
        };
        let symbol = self
            .tick()
            .map(|tick| {
                format!(
                    "{} · {} · {}",
                    SOURCES[tick.source],
                    tick.label,
                    tick.price.normalize()
                )
            })
            .unwrap_or_else(|| "选择交易对".into());
        v.heading = symbol.into();
        match t.name.as_str() {
            "计算器" => {
                v.help = "线性合约 · 数量按标的币输入，结果以 USDT 计。".into();
                v.note = "按开平各 0.05% 估算，不含资金费、滑点和强平。仅供测算。".into();
                v.button = "计算盈亏".into();
                v.inputs = format!(
                    "{}|{}|{}|{}",
                    ui.get_tool_entry(),
                    ui.get_tool_exit(),
                    ui.get_tool_amount(),
                    ui.get_tool_gear()
                )
                .into();
                v.rows = model(t.rows.clone());
            }
            "合约分析" | "精选策略" => {
                v.heading = format!("{} · {}", v.heading, BARS[ui.get_period() as usize]).into();
                v.rows = model(t.rows.clone());
                if t.name == "合约分析" {
                    v.help = "最近 20 根已收盘 K 线 · 波动率按单根对数收益计算。".into();
                    v.note = "RSI 以最近 14 次收盘变化计算，区间位置按高低点计算。".into();
                    v.button = "刷新分析".into();
                } else {
                    v.help = [
                        "短期均线高于长期均线时持有，反之退出。",
                        "快速 EMA 高于慢速 EMA 时持有，反之退出。",
                        "收盘低于下轨时入场，回到中轨时退出。",
                    ][t.choice]
                        .into();
                    let assumptions = "仅做多，下一根开盘成交，末根收盘退出。买卖各计 0.05%，不含滑点及资金费。历史回测不会下单。";
                    v.note = assumptions.into();
                    v.button = "重新回测".into();
                }
                if let Some(bar) = analytics::closed(&self.bars, ui.get_period(), now())
                    .ok()
                    .and_then(|bars| bars.last())
                {
                    v.note = format!("{}\n{}", time_label(bar.ts), v.note).into();
                }
            }
            "合约冷静期" => {
                v.heading = "本机全部账户".into();
                v.help = "暂停手动、AI 和远程新增合约开仓。现货、平仓与撤单不受影响。".into();
                let limits = "已有挂单仍可能成交。仅约束本机，其他设备与交易所不受限制。确认后无法提前解除。";
                v.note = limits.into();
                if self.ensure_open_allowed().is_ok() {
                    v.button = "核对冷静期".into();
                }
            }
            "预警" => {
                v.note = "应用运行且收到行情时触发一次。记录保存在本机，最多 32 条。".into();
                v.rows = model(t.alerts.iter().map(Alert::row).collect());
                v.button = "添加价格预警".into();
            }
            _ => {
                if let Some(way) = t.way {
                    self.cash_view(ui, way, &mut v);
                }
            }
        }
        ui.set_tool_view(v);
    }

    fn cash_view(&self, ui: &MainWindow, way: Way, v: &mut UtilityView) {
        let t = &self.tools;
        v.heading = format!("{} · {}", ui.get_scope(), way.title()).into();
        v.receipt = t.receipt.message.as_str().into();
        if t.writing.is_some() {
            v.help = "正在提交，请勿重复操作".into();
            return;
        }
        if t.receipt.verify {
            v.help = "上一笔资金操作尚未核实，请先核对账户余额和记录。".into();
            v.button = "已核对记录".into();
            return;
        }
        if t.picking != 0 {
            let (list, selected) = if t.picking == 1 {
                (&t.catalog.from, Some(t.from))
            } else {
                (&t.catalog.to, t.to)
            };
            v.rows = model(
                list.iter()
                    .enumerate()
                    .map(|(i, c)| Row {
                        key: i.to_string().into(),
                        name: c.label().into(),
                        flag: selected == Some(i),
                        ..Default::default()
                    })
                    .collect(),
            );
            return;
        }
        if ui.get_mode() == 1 && way.transfer() {
            v.help = "服务器模拟账户没有独立资金账户。可使用本地模拟或 OKX 账户。".into();
            return;
        }
        if ui.get_mode() < 2 && way == Way::Repay {
            v.help = "当前模拟账户没有借贷负债。".into();
            return;
        }
        v.refreshable = true;
        if ui.get_mode() == 0 && way.transfer() {
            v.help = format!(
                "{}  {} USDT\n{}  {} USDT",
                "交易可用",
                self.book.free().normalize(),
                "资金账户",
                self.book.funding.normalize()
            )
            .into();
        }
        v.note = match way {
            Way::Convert if ui.get_mode() == 0 => {
                "按当前行情卖出整笔不超过 10 USDT 的现货，按本地模拟手续费结算。"
            }
            Way::Convert if ui.get_mode() == 1 => {
                "按市价卖出不超过 10 USDT 的整笔股票代币，成交以服务器回报为准。"
            }
            Way::Convert => "交易账户 · 整笔兑换，到账按实际成交计算。",
            Way::Repay => "仅使用选定币种，可能发生兑换或部分偿还。",
            _ => "仅限本人资金账户和交易账户互转，不使用借款。",
        }
        .into();
        if v.reading {
            return;
        }
        let Some(coin) = t.catalog.from.get(t.from) else {
            if t.received.is_some() {
                v.note = match way {
                    Way::Repay => "没有可偿还的负债",
                    Way::Convert => "暂无符合条件的小额资产，请刷新行情和余额。",
                    _ => "无可划转余额",
                }
                .into();
            }
            return;
        };
        v.from = coin.label().into();
        if !way.transfer() {
            if t.catalog.to.is_empty() {
                v.note = "暂无可用目标币种".into();
                return;
            }
            v.to =
                t.to.and_then(|i| t.catalog.to.get(i))
                    .map(|c| c.label())
                    .unwrap_or_else(|| "请选择目标币种".into())
                    .into();
        }
        if self.session.as_ref().is_some_and(|s| !s.can_trade())
            || self.session.is_none() && !self.personal.writer()
        {
            v.note = "账户为只读，无法操作".into();
            return;
        }
        v.button = match way {
            Way::Repay => "核对还款",
            Way::Convert => "核对兑换",
            _ => "核对划转",
        }
        .into();
    }

    pub(super) fn review_utility(
        &mut self,
        ui: &MainWindow,
        approval: Approval,
        title: &str,
        details: String,
    ) -> Result<()> {
        ensure!(
            !self.busy && self.prompt.is_none() && self.tools.writing.is_none(),
            "正在同步账户，请稍候"
        );
        ui.set_details(details.into());
        ui.set_dialog(title.into());
        ui.set_confirm_label("确认".into());
        self.prompt = Some(Prompt::Utility(Box::new(approval)));
        self.start_confirmation(ui, 30, true);
        Ok(())
    }

    pub(super) fn review_money(&mut self, ui: &MainWindow) -> Result<()> {
        let t = &self.tools;
        let way = t.way.context("无效操作")?;
        let owner = self.identity()?;
        ensure!(
            owner == t.owner && self.session.as_ref().map_or(0, |s| s.mode) == ui.get_mode(),
            CHANGED
        );
        if t.receipt.verify {
            return self.review_utility(
                ui,
                Approval::Reviewed {
                    owner,
                    id: t.receipt.id.clone(),
                },
                "已核对记录",
                format!(
                    "{}\n{}\n{}",
                    ui.get_scope(),
                    t.receipt.message,
                    "确认已在交易所核实结果。此操作不会重复提交。"
                ),
            );
        }
        if let Some(session) = &self.session {
            ensure!(
                session.can_trade() && !session.expired(),
                "账户为只读，无法操作"
            );
        } else {
            self.personal.can_write()?;
        }
        let from = t.catalog.from.get(t.from).context("无可用余额")?.clone();
        let to = t.to.and_then(|i| t.catalog.to.get(i)).cloned();
        let amount = if way.transfer() {
            number(&ui.get_tool_amount())?
        } else {
            from.amount.context("无可用余额")?
        };
        let plan = Plan {
            way,
            from,
            to,
            amount,
        };
        t.catalog.check(&plan)?;
        if self.session.is_none() {
            Catalog::paper(self, way).check(&plan)?;
            if way.transfer() {
                ensure!(amount.scale() <= 8, "划转金额最多八位小数");
            }
        }
        let deadline = t.received.context("请刷新账户")? + Duration::from_secs(60);
        ensure!(Instant::now() < deadline, "余额或报价已变化，请刷新");
        let details = format!(
            "{}\n{}\n{}",
            ui.get_scope(),
            plan.details(),
            "请核对币种和金额，提交后无法撤回。"
        );
        let deadline = deadline.min(Instant::now() + Duration::from_secs(30));
        self.review_utility(
            ui,
            Approval::Money {
                owner,
                mode: ui.get_mode(),
                plan,
                deadline,
            },
            way.title(),
            details,
        )
    }

    pub(in crate::desk) fn apply_utility(
        &mut self,
        ui: &MainWindow,
        approval: Approval,
    ) -> Result<()> {
        ensure!(
            !self.busy && self.tools.writing.is_none() && ui.get_page() == 1,
            "正在同步账户，请稍候"
        );
        match approval {
            Approval::Pause(i) => {
                self.ensure_open_allowed()?;
                let until = now() + TIMES[i];
                self.store.set(PAUSE, &until)?;
                self.tools.until = until;
                self.pump_tools(ui);
                self.note(ui, "合约冷静期已开启");
            }
            Approval::Reviewed { owner, id } => {
                ensure!(owner == self.identity()?, CHANGED);
                let key = Self::wallet_record(&owner);
                let mut receipt = self.store.get::<Receipt>(&key)?.context(CHANGED)?;
                ensure!(id == receipt.id && receipt.verify, CHANGED);
                receipt.verify = false;
                receipt.message = format!("已人工核对 · {}", receipt.message);
                self.store.set(&key, &receipt)?;
                self.tools.receipt = receipt;
                self.note(ui, "已记录人工核对");
            }
            Approval::Money {
                owner,
                mode,
                plan,
                deadline,
            } => {
                ensure!(
                    mode == ui.get_mode()
                        && owner == self.identity()?
                        && self.session.as_ref().map_or(0, |s| s.mode) == mode,
                    CHANGED
                );
                ensure!(Instant::now() < deadline, "确认超时，请重新核对");
                let Some(session) = self.session.clone() else {
                    plan.paper(self)?;
                    self.note(ui, "模拟操作完成");
                    return Ok(());
                };
                ensure!(
                    (matches!(mode, 2 | 3) || mode == 1 && plan.way == Way::Convert)
                        && session.can_trade()
                        && !session.expired(),
                    "账户为只读，无法操作"
                );
                let key = Self::wallet_record(&owner);
                ensure!(
                    !self.store.get::<Receipt>(&key)?.is_some_and(|r| r.verify),
                    "请核对上一笔资金操作"
                );
                let id = format!(
                    "f{}{}",
                    chrono::Utc::now().timestamp_micros(),
                    std::process::id()
                );
                let receipt = Receipt {
                    id: id.clone(),
                    verify: true,
                    message: format!(
                        "{} · {} · {} {}\n{}",
                        time_label(now()),
                        plan.way.title(),
                        plan.amount.normalize(),
                        plan.from.name,
                        id
                    ),
                };
                // Persist before sending. A crash or unknown response requires reconciliation.
                self.store.set(&key, &receipt)?;
                self.tools.writing = Some((owner, receipt));
                self.set_busy(ui, true);
                self.tools.post = job(move || {
                    let mut sent = false;
                    Ok(match plan.send(&session, &id, deadline, &mut sent) {
                        Ok(result) => result,
                        Err(e) if !sent => (format!("未提交 · {e}"), false),
                        Err(e) => (format!("结果待核对，请勿重复提交 · {e}"), true),
                    })
                });
                self.note(ui, "正在提交，请勿重复操作");
            }
        }
        Ok(())
    }
}
