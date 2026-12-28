//! Only the host UI can arm the remote account. Network workers cannot execute orders.
mod enrollment;
use super::*;
use crate::{
    remote::{
        self,
        link::{self, Event, Link, Peer},
        Command, Intent, Unit, Wire,
    },
    session::Exposure,
};
use std::collections::VecDeque;

#[derive(Clone)]
struct Limits {
    single: D,
    daily: D,
    leverage: u32,
}
#[derive(Clone)]
struct Request {
    id: String,
    peer: Peer,
    command: Command,
    arrived: Instant,
}
#[derive(Clone)]
struct Leg {
    position: Exposure,
    close: bool,
    price: D,
    amount: D,
    cap: D,
}
struct Plan {
    intent: Intent,
    legs: Vec<Leg>,
    total: D,
    preview: String,
}
struct Pending {
    token: String,
    request: Request,
    plan: Plan,
    at: Instant,
}
enum ResultMsg {
    Order {
        client: String,
        submitted: bool,
        result: Result<String>,
    },
    Hint(Result<String>),
}
struct Active {
    request: Request,
    results: Receiver<ResultMsg>,
    remaining: usize,
    finished: usize,
    is_trade: bool,
    failure: Option<String>,
}
#[derive(Default)]
pub(super) struct Control {
    enrollment: Option<enrollment::Enrollment>,
    link: Option<Link>,
    host: bool,
    account: String,
    mode: i32,
    peer: Option<Peer>,
    limits: Option<Limits>,
    trust: bool,
    queue: VecDeque<Request>,
    pending: Option<Pending>,
    active: Option<Active>,
    memory: Option<(Exposure, Instant)>,
    last: Option<(Intent, Instant)>,
    next_state: Option<Instant>,
    phone_confirm: Option<(String, String, Instant)>,
    last_send: Option<Instant>,
    device: String,
    history_dirty: bool,
    resumed: Option<Request>,
}
fn unit(mode: i32) -> &'static str {
    if mode >= 2 {
        "张"
    } else {
        "币"
    }
}
fn name(p: &Exposure) -> &str {
    p.market.strip_prefix("0:").unwrap_or(&p.market)
}
fn exposures(d: &Desk) -> Vec<Exposure> {
    if d.session.is_some() {
        return d.account.exposure.clone();
    }
    d.book
        .positions
        .iter()
        .map(|p| Exposure {
            id: p.order.id.to_string(),
            market: p.order.market.clone(),
            qty: p.order.qty,
            long: p.order.long,
        })
        .collect()
}
fn pos_text(rows: &[Exposure], mode: i32) -> String {
    if rows.is_empty() {
        return "暂无持仓".into();
    }
    let mut lines = rows
        .iter()
        .take(30)
        .map(|p| {
            format!(
                "{}  {} {} {}",
                name(p),
                if p.long { "多" } else { "空" },
                p.qty,
                unit(mode)
            )
        })
        .collect::<Vec<_>>();
    if rows.len() > 30 {
        lines.push(format!("另有 {} 笔，请在主机查看", rows.len() - 30))
    }
    lines.join("\n")
}
fn guarded_total(qty: D, price: D, multiplier: D) -> Result<(D, D)> {
    let base = qty
        .checked_mul(price)
        .and_then(|v| v.checked_mul(multiplier))
        .filter(|v| *v > D::ZERO)
        .context("委托金额无效")?;
    let cap = base.checked_mul(D::new(1005, 3)).context("委托金额过大")?;
    Ok((base, cap))
}
fn complete_account(d: &Desk) -> Result<()> {
    if let Some(s) = d.session.as_ref() {
        ensure!(
            !s.expired() && d.account_at.is_some_and(|t| t.elapsed().as_secs() < 60),
            "账户状态过期，请先在主机同步"
        );
    }
    Ok(())
}
fn state(d: &Desk, ui: &MainWindow, policy: String) -> Wire {
    let positions = if complete_account(d).is_err() {
        "账户同步中，无法显示最新持仓".to_owned()
    } else {
        let mut s = pos_text(&exposures(d), ui.get_mode());
        if d.account.incomplete {
            s.push_str("\n部分仓位不在支持范围，请在主机核对")
        }
        s
    };
    Wire::State {
        scope: ui.get_scope().to_string(),
        strategy: if d.ai_active() {
            "自动策略运行中"
        } else {
            "自动策略未运行"
        }
        .into(),
        positions,
        policy,
    }
}
impl Control {
    pub(super) fn updating_blocked(&self) -> bool {
        self.active.is_some() || self.link.is_some() || self.enrollment.is_some()
    }

    pub(super) fn init(&mut self, d: &Desk, ui: &MainWindow) -> Result<()> {
        self.device = match d.store.get::<String>("remote-device")? {
            Some(s) => s,
            None => {
                let s = link::device()?;
                d.store.set("remote-device", &s)?;
                s
            }
        };
        ui.set_rc_device(self.device.clone().into());
        ui.set_rc_host(!cfg!(any(target_os = "android", target_os = "ios")));
        ui.set_rc_addr(
            d.store
                .get::<String>("remote-address")?
                .unwrap_or_default()
                .into(),
        );
        ui.set_rc_allowed(
            d.store
                .get::<String>("remote-allowed")?
                .unwrap_or_default()
                .into(),
        );
        Ok(())
    }
    fn policy(&self) -> String {
        match &self.limits {
            None => "只允许查询和暂停，远程下单与恢复已关闭".into(),
            Some(l) => format!(
                "{} · 单笔 {} / 每日 {} USDT · 逐仓 {}× · 数量用{}",
                if self.trust {
                    "高危 · 免确认"
                } else {
                    "安全模式 · 交易需确认"
                },
                l.single,
                l.daily,
                l.leverage,
                unit(self.mode)
            ),
        }
    }
    fn local_state(&self, d: &Desk, ui: &MainWindow) {
        if let Wire::State {
            scope,
            strategy,
            positions,
            policy,
        } = state(d, ui, self.policy())
        {
            Self::display(ui, scope, strategy, positions, policy)
        }
        ui.set_rc_armed(self.limits.is_some());
        ui.set_rc_trust(self.trust);
    }
    fn display(
        ui: &MainWindow,
        scope: String,
        strategy: String,
        positions: String,
        policy: String,
    ) {
        ui.set_rc_scope(format!("{scope} · {strategy}").into());
        ui.set_rc_positions(positions.into());
        ui.set_rc_trust(policy.contains("免确认"));
        ui.set_rc_policy(policy.into());
    }
    fn write(&mut self, d: &Desk, peer: &Peer, id: &str, stage: &str, text: &str) -> Result<()> {
        d.store
            .remote_log(&peer.device, &peer.ip, id, stage, text)?;
        self.history_dirty = true;
        Ok(())
    }
    fn receipt(
        &mut self,
        d: &Desk,
        r: &Request,
        stage: &str,
        detail: &str,
        token: Option<String>,
    ) -> Result<()> {
        self.write(d, &r.peer, &r.id, stage, detail)?;
        if r.peer.live() {
            r.peer.send(Wire::Receipt {
                id: r.id.clone(),
                stage: stage.into(),
                detail: detail.into(),
                confirm: token,
            })?;
        }
        Ok(())
    }
    fn reset_peer(&mut self, d: &mut Desk, ui: &MainWindow, reason: &str) {
        if let Some(p) = self.peer.take() {
            p.closed.store(true, Ordering::Release);
            self.limits = None;
            ui.set_rc_armed(false);
            if self.resumed.take().is_some() && d.ai_active() {
                let _ = d.ai_end(ui, "远程已断开，已暂停由手机恢复的策略");
            }
            let _ = self.write(d, &p, "-", "连接断开", reason);
        }
        if let Some(p) = self.pending.take() {
            let _ = self.write(
                d,
                &p.request.peer,
                &p.request.id,
                "执行失败",
                "连接断开，确认已失效",
            );
        }
        for r in self.queue.drain(..) {
            let _ = d.store.remote_log(
                &r.peer.device,
                &r.peer.ip,
                &r.id,
                "执行失败",
                "连接断开，未执行",
            );
        }
        self.memory = None;
        self.phone_confirm = None;
        self.trust = false;
        self.next_state = None;
        ui.set_rc_online(false);
        ui.set_rc_trust(false);
        ui.set_rc_confirm("".into());
        ui.set_rc_danger("".into());
        ui.set_rc_scope("".into());
        ui.set_rc_positions("".into());
        ui.set_rc_policy("".into());
    }
    pub(super) fn stop(&mut self, d: &mut Desk, ui: &MainWindow, reason: &str) {
        let host = self.host && self.link.is_some();
        self.clear_pairing(ui);
        self.link = None;
        self.reset_peer(d, ui, reason);
        self.limits = None;
        self.account.clear();
        self.host = false;
        ui.set_rc_active(false);
        ui.set_rc_armed(false);
        ui.set_rc_code("".into());
        ui.set_rc_secret("".into());
        ui.set_rc_status(reason.into());
        ui.set_rc_show_code(false);
        ui.set_rc_input("".into());
        ui.set_rc_result("".into());
        if host {
            if d.ai_active() {
                let _ = d.ai_end(ui, "远程已紧急切断，自动交易已暂停");
            }
            let _ = d.store.remote_log("本机", "-", "-", "紧急切断", reason);
            self.history_dirty = true;
        }
    }
    pub(super) fn action(
        &mut self,
        d: &mut Desk,
        ui: &MainWindow,
        key: &str,
        arg: &str,
    ) -> Result<()> {
        ui.set_flash("".into());
        match key {
            "rc-pair" => self.pair_action(d, ui, arg)?,
            "rc-method" => {
                ensure!(
                    self.enrollment.is_none() && self.link.is_none(),
                    "请先取消配对"
                );
                let method = arg.parse::<i32>()?;
                ensure!((0..=2).contains(&method), "配对方式无效");
                self.clear_pairing(ui);
                ui.set_rc_secret("".into());
                ui.set_rc_method(method);
            }
            "rc-open" => {
                ensure!(d.prompt.is_none(), "请先处理当前弹窗");
                self.suggest_addresses(ui);
                ui.set_rc_open(true);
                ui.set_rc_history(d.store.remote_history(None, 40)?.into());
                ui.set_flash("".into());
                if self.link.is_none() {
                    ui.set_rc_status("未连接 · 支持局域网或 Tailscale".into());
                }
            }
            "rc-close" => {
                self.clear_pairing(ui);
                ui.set_rc_open(false);
                ui.set_rc_show_code(false);
                ui.set_rc_secret("".into());
                ui.set_rc_danger("".into());
            }
            "rc-cut" => {
                self.stop(d, ui, "已切断远程，已发送的订单不会被撤销");
                d.note(ui, "远程已切断");
            }
            "rc-role" => {
                ensure!(
                    self.link.is_none() && self.enrollment.is_none(),
                    "请先关闭连接"
                );
                ensure!(matches!(arg, "host" | "client"), "设备角色无效");
                ui.set_rc_addr("".into());
                self.clear_pairing(ui);
                ui.set_rc_host(arg == "host");
                ui.set_rc_method(i32::from(arg == "client" && ui.get_desktop()));
                self.suggest_addresses(ui);
                ui.set_rc_secret("".into());
                ui.set_rc_status("未连接".into());
            }
            "rc-start" => {
                ensure!(
                    self.link.is_none()
                        && self.active.is_none()
                        && self.enrollment.is_none()
                        && !d.busy,
                    "请等待上一次操作完成"
                );
                let addr = link::address(&ui.get_rc_addr())?;
                let host = ui.get_rc_host();
                d.store.set("remote-address", &addr.to_string())?;
                ui.set_rc_addr(addr.to_string().into());
                let conn = if host {
                    self.account = d.identity()?;
                    self.mode = ui.get_mode();
                    let allowed = ui.get_rc_allowed().trim().to_string();
                    let (conn, code) = link::listen(addr, &allowed)?;
                    d.store.set("remote-allowed", &allowed)?;
                    d.store.remote_log(
                        "本机",
                        "-",
                        "-",
                        "主机开启",
                        &format!("白名单 {allowed} · {}", ui.get_scope()),
                    )?;
                    ui.set_rc_code(code.into());
                    ui.set_rc_show_code(true);
                    ui.set_rc_status("等待白名单设备连接".into());
                    self.local_state(d, ui);
                    conn
                } else {
                    let conn = link::connect(addr, &self.device, &ui.get_rc_secret())?;
                    ui.set_rc_secret("".into());
                    ui.set_rc_status("正在安全连接…".into());
                    conn
                };
                self.host = host;
                self.link = Some(conn);
                ui.set_rc_active(true);
                self.history_dirty = true;
            }
            "rc-arm" => {
                ensure!(
                    self.host
                        && self.link.is_some()
                        && self.account == d.identity()?
                        && self.mode == ui.get_mode()
                        && self.limits.is_none(),
                    "请先启动当前账户的主机"
                );
                ensure!(
                    d.session
                        .as_ref()
                        .is_none_or(|s| s.can_trade() && !s.expired()),
                    "账户只读或已过期"
                );
                let single = number(&ui.get_rc_single())?;
                let daily = number(&ui.get_rc_daily())?;
                let leverage = ui
                    .get_rc_leverage()
                    .parse::<u32>()
                    .context("请输入逐仓杠杆")?;
                ensure!(
                    single <= daily && (1..=50).contains(&leverage),
                    "单笔不得超过单日额度，杠杆限 1–50 倍"
                );
                ensure!(
                    ui.get_rc_danger().as_str() == "允许交易",
                    "请在主机输入「允许交易」"
                );
                d.store.remote_log(
                    "本机",
                    "-",
                    "-",
                    "允许交易",
                    &format!("{} · {single}/{daily} USDT · {leverage}×", ui.get_scope()),
                )?;
                self.limits = Some(Limits {
                    single,
                    daily,
                    leverage,
                });
                self.trust = false;
                self.next_state = None;
                ui.set_rc_danger("".into());
                self.local_state(d, ui);
                self.history_dirty = true;
            }
            "rc-trust" => {
                ensure!(
                    self.host
                        && self.limits.is_some()
                        && self.peer.as_ref().is_some_and(Peer::live)
                        && self.pending.is_none()
                        && self.active.is_none()
                        && self.queue.is_empty(),
                    "请先连接并处理所有待确认请求"
                );
                ensure!(
                    self.trust || ui.get_rc_danger().as_str() == "同意免确认",
                    "免确认会直接提交市价单，请在主机输入「同意免确认」"
                );
                d.store.remote_log(
                    "本机",
                    "-",
                    "-",
                    "信任模式",
                    if self.trust { "关闭" } else { "手动开启" },
                )?;
                self.trust = !self.trust;
                self.next_state = None;
                ui.set_rc_danger("".into());
                self.local_state(d, ui);
                self.history_dirty = true;
            }
            "rc-kill" => {
                ensure!(!self.host, "请使用主机切断按钮");
                let peer = self.peer.clone().context("未连接，请在主机切断")?;
                let id = link::token()?;
                self.write(d, &peer, &id, "发送", "紧急切断")?;
                peer.send(Wire::Request {
                    id,
                    command: Command::Emergency,
                })?;
                ui.set_rc_result("已请求切断，等候主机应答".into());
            }
            "rc-send" => {
                ensure!(!self.host, "请在控制端发送指令");
                let p = self.peer.clone().context("远程主机尚未连接")?;
                ensure!(
                    self.last_send
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(650)),
                    "操作太快，请稍后再试"
                );
                let command = match arg {
                    "positions" => Command::Quick(Intent::Positions),
                    "status" => Command::Quick(Intent::Status),
                    "pause" => Command::Quick(Intent::Pause),
                    "resume" => Command::Quick(Intent::Resume),
                    "all" => Command::Quick(Intent::CloseAll),
                    "logs" => Command::Quick(Intent::Logs),
                    "confirm" | "cancel" => {
                        let (token, _, stamp) =
                            self.phone_confirm.as_ref().context("没有需要确认的交易")?;
                        ensure!(
                            stamp.elapsed().as_secs() < 30,
                            "确认已过期，请重新发出交易请求"
                        );
                        if arg == "confirm" {
                            Command::Confirm(token.clone())
                        } else {
                            Command::Cancel(token.clone())
                        }
                    }
                    "text" => {
                        let text = ui.get_rc_input().to_string();
                        ensure!(
                            !text.trim().is_empty()
                                && text.len() <= 600
                                && !text.chars().any(char::is_control),
                            "请输入一条简短指令"
                        );
                        Command::Text(text)
                    }
                    _ => bail!("未知快捷操作"),
                };
                let id = link::token()?;
                let label = match &command {
                    Command::Emergency => "紧急切断".into(),
                    Command::Confirm(_) => "确认交易".into(),
                    Command::Cancel(_) => "取消交易".into(),
                    Command::Text(t) => t.clone(),
                    Command::Quick(i) => format!("{i:?}"),
                };
                self.write(d, &p, &id, "发送", &label)?;
                p.send(Wire::Request { id, command })?;
                if matches!(arg, "confirm" | "cancel") {
                    self.phone_confirm = None;
                    ui.set_rc_confirm("".into());
                }
                if arg == "text" {
                    ui.set_rc_input("".into());
                }
                self.last_send = Some(Instant::now());
                ui.set_rc_result("已发送，等待主机回执".into());
            }
            _ => bail!("未知远程操作"),
        }
        Ok(())
    }

    pub(super) fn reserve_strategy(
        &self,
        store: &mut Store,
        sizes: &HashMap<String, D>,
        o: &Order,
        price: D,
    ) -> Result<Option<Peer>> {
        let Some(r) = &self.resumed else {
            return Ok(None);
        };
        let l = self.limits.as_ref().context("远程下单权限已关闭")?;
        ensure!(
            r.peer.live() && self.peer.as_ref().is_some_and(|p| p.same(&r.peer)),
            "恢复策略的远程连接已失效"
        );
        ensure!(o.leverage <= l.leverage, "策略杠杆超过远程主机设置");
        let m = if self.mode >= 2 {
            *sizes
                .get(o.market.trim_start_matches("0:"))
                .context("无法核实合约面值")?
        } else {
            D::ONE
        };
        let (_, amount) = guarded_total(o.qty, price, m)?;
        ensure!(amount <= l.single, "策略触发远程单笔限额");
        store.remote_budget(&link::token()?, amount, l.daily, true)?;
        store.remote_log(
            &r.peer.device,
            &r.peer.ip,
            &r.id,
            "远程恢复策略下单",
            &format!("{} · {amount} USDT", o.market),
        )?;
        Ok(Some(r.peer.clone()))
    }
    fn valid(&self, d: &Desk, ui: &MainWindow, r: &Request) -> Result<()> {
        ensure!(
            self.host
                && self.link.is_some()
                && r.peer.live()
                && self.peer.as_ref().is_some_and(|p| p.same(&r.peer)),
            "连接已失效"
        );
        ensure!(
            self.account == d.identity()? && self.mode == ui.get_mode(),
            "账户已变化，重新配对"
        );
        ensure!(
            r.arrived.elapsed().as_secs() < 20,
            "指令排队超时，请重新发送"
        );
        Ok(())
    }
    fn plan(&self, d: &mut Desk, ui: &MainWindow, intent: Intent, id: &str) -> Result<Plan> {
        let limits = self.limits.as_ref().context("主机未允许远程交易")?;
        ensure!(
            !d.busy && d.prompt.is_none() && !d.ai_active(),
            "主机正在处理操作或自动交易，请先暂停并核对账户"
        );
        complete_account(d)?;
        ensure!(
            d.session.as_ref().is_none_or(|s| s.can_trade()) && !d.account.incomplete,
            "只读账户或持仓列表不完整，请在主机核对"
        );
        let all = exposures(d);
        let close = !matches!(intent, Intent::Open { .. });
        let targets = match &intent {
            Intent::CloseAll => all,
            Intent::Close { symbol } => {
                let targets = all
                    .into_iter()
                    .filter(|p| p.market == format!("0:{symbol}-USDT-SWAP"))
                    .collect::<Vec<_>>();
                ensure!(targets.len() <= 1, "同一标的存在多个仓位，请在主机指定仓位");
                targets
            }
            Intent::Open {
                symbol,
                long,
                quantity,
                unit: given,
            } => {
                d.ensure_open_allowed()?;
                let expected = if self.mode >= 2 {
                    Unit::Contract
                } else {
                    Unit::Coin
                };
                ensure!(
                    *given == Some(expected),
                    "当前账户请用「{}」明确数量，例如「开一个 ETH 多单，数量 1 {}」。",
                    unit(self.mode),
                    unit(self.mode)
                );
                let market = format!("0:{symbol}-USDT-SWAP");
                ensure!(
                    !all.iter().any(|p| p.market == market)
                        && !d
                            .book
                            .pending
                            .iter()
                            .any(|o| d.session.is_none() && o.market == market)
                        && !d.account.orders.iter().any(|r| r.title == market[2..]),
                    "同标的已有持仓或挂单，禁止远程加仓"
                );
                vec![Exposure {
                    id: String::new(),
                    market,
                    qty: *quantity,
                    long: *long,
                }]
            }
            _ => bail!("不是交易指令"),
        };
        ensure!(!targets.is_empty(), "没有符合条件的持仓");
        let unresolved = d.store.unresolved()?;
        let mut legs = vec![];
        let mut total = D::ZERO;
        for pos in targets {
            ensure!(
                pos.market.starts_with("0:")
                    && pos.market.ends_with("-USDT-SWAP")
                    && pos.qty > D::ZERO,
                "含非 OKX USDT 永续仓位，已整批拒绝"
            );
            ensure!(
                !unresolved.iter().any(|(_, s)| s == name(&pos)),
                "存在待核对委托，已拦截"
            );
            let price = d.current(&pos.market)?.price;
            let multiplier = if self.mode >= 2 {
                *d.contract_sizes
                    .get(name(&pos))
                    .context("无法核实合约面值，请先刷新 OKX 永续行情")?
            } else {
                D::ONE
            };
            let (amount, cap) = guarded_total(pos.qty, price, multiplier)?;
            ensure!(cap <= limits.single, "已触发单笔远程限额，含 0.5% 报价缓冲");
            total = total.checked_add(cap).context("总额超限")?;
            let leg = Leg {
                position: pos,
                price,
                amount,
                cap,
                close,
            };
            if let Operation::Open(o) = leg.operation(limits.leverage) {
                o.validate(price)?;
            }
            legs.push(leg);
        }
        d.store.remote_budget(id, total, limits.daily, false)?;
        let mut preview = format!(
            "{} · 市价 · {} 笔 · 预占 {} USDT\n",
            ui.get_scope(),
            legs.len(),
            total.normalize()
        );
        if !close {
            preview.push_str(&format!("逐仓 {}× · 不附加止盈止损\n", limits.leverage));
        }
        for leg in &legs {
            let p = &leg.position;
            preview.push_str(&format!(
                "{}{} {} {} {} · 约 {} USDT\n",
                if close { "平" } else { "开" },
                if p.long { "多" } else { "空" },
                name(p),
                p.qty,
                unit(self.mode),
                leg.amount.normalize()
            ));
        }
        ensure!(preview.len() <= 9500, "持仓过多，无法完整预览，已拒绝");
        Ok(Plan {
            intent,
            legs,
            total,
            preview,
        })
    }
    fn submit(&mut self, d: &mut Desk, ui: &MainWindow, r: &Request, plan: Plan) -> Result<()> {
        self.valid(d, ui, r)?;
        if plan.legs.iter().any(|leg| !leg.close) {
            d.ensure_open_allowed()?;
        }
        if d.session.is_none() {
            d.personal.can_write()?;
        }
        let l = self.limits.clone().context("远程交易未授权")?;
        let mut local = d.book.clone();
        if d.session.is_none() {
            for leg in &plan.legs {
                let p = &leg.position;
                if let Operation::Open(o) = leg.operation(l.leverage) {
                    local.place(o, leg.price)?;
                } else {
                    local.close(p.id.parse()?, Some(p.qty), leg.price, "远程平仓")?;
                }
            }
        }
        self.write(d, &r.peer, &r.id, "风控通过", &plan.preview)?;
        d.store.remote_budget(&r.id, plan.total, l.daily, true)?;
        self.memory = None;
        if let Some(session) = d.session.clone() {
            let mut orders: Vec<(String, Leg)> = vec![];
            for (index, leg) in plan.legs.into_iter().enumerate() {
                let mut client = String::new();
                if self.mode >= 2 {
                    client = format!(
                        "r{}{}{}",
                        chrono::Utc::now().timestamp_micros(),
                        std::process::id(),
                        index
                    );
                    if let Err(e) = d.store.reserve(&client, name(&leg.position)) {
                        for (id, _) in &orders {
                            d.store.finish(id, "not-sent")?;
                        }
                        return Err(e);
                    }
                }
                orders.push((client, leg));
            }
            let (tx, rx) = mpsc::channel();
            let peer = r.peer.clone();
            let deadline = Instant::now() + Duration::from_secs(45);
            self.active = Some(Active {
                request: r.clone(),
                results: rx,
                remaining: orders.len(),
                finished: 0,
                is_trade: true,
                failure: None,
            });
            d.set_busy(ui, true);
            std::thread::spawn(move || {
                let mut halt = false;
                for (client, leg) in orders {
                    let mut submitted = false;
                    let result = if halt {
                        Err(anyhow::anyhow!("前序失败，剩余委托未发送"))
                    } else {
                        leg.send(
                            &session,
                            &peer,
                            deadline,
                            l.leverage,
                            &client,
                            &mut submitted,
                        )
                    };
                    halt |= result.is_err();
                    if tx
                        .send(ResultMsg::Order {
                            client,
                            submitted,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        } else {
            self.valid(d, ui, r)?;
            d.persist(local)?;
            d.render(ui);
            self.receipt(
                d,
                r,
                "执行成功",
                &format!("本地模拟已完成 {} 笔", plan.legs.len()),
                None,
            )?;
        }
        self.next_state = None;
        Ok(())
    }
    fn handle(&mut self, d: &mut Desk, ui: &MainWindow, r: &Request) -> Result<()> {
        self.valid(d, ui, r)?;
        let intent = match &r.command {
            Command::Emergency => bail!("紧急切断应由传输层优先执行"),
            Command::Confirm(token) | Command::Cancel(token) => {
                let p = self
                    .pending
                    .as_ref()
                    .context("没有待确认交易，请重新发出指令")?;
                ensure!(
                    p.request.peer.same(&r.peer) && p.token == *token,
                    "确认令牌无效"
                );
                let pending = self.pending.take().unwrap();
                let original = &pending.request;
                if matches!(r.command, Command::Cancel(_)) {
                    self.receipt(d, original, "已取消", "没有提交订单", None)?;
                    return self.receipt(d, r, "执行成功", "待确认委托已取消", None);
                }
                self.receipt(d, r, "解析成功", "确认上一笔交易", None)?;
                let result =
                    (|| -> Result<()> {
                        ensure!(pending.at.elapsed().as_secs() < 30, "二次确认已过期");
                        let next = self.plan(d, ui, pending.plan.intent.clone(), &r.id)?;
                        ensure!(
                            next.legs.len() == pending.plan.legs.len()
                                && next.legs.iter().zip(&pending.plan.legs).all(|(a, b)| a
                                    .position
                                    == b.position
                                    && a.close == b.close
                                    && a.amount <= b.cap
                                    && a.amount >= b.amount - (b.cap - b.amount)),
                            "行情或持仓已变化，原确认失效，请重新下达"
                        );
                        self.receipt(d, r, "校验通过", "已重新核对账户、持仓、报价和额度", None)?;
                        self.receipt(
                            d,
                            original,
                            "已确认",
                            &format!("关联确认请求 {}", r.id),
                            None,
                        )?;
                        self.submit(d, ui, r, next)
                    })();
                if let Err(e) = &result {
                    self.receipt(d, original, "执行失败", &e.to_string(), None)?;
                }
                return result;
            }
            Command::Quick(i) => i.clone().checked()?,
            Command::Text(text) => {
                let positions = exposures(d);
                let context = self
                    .memory
                    .as_ref()
                    .filter(|(p, t)| {
                        t.elapsed().as_secs() < 90
                            && positions.as_slice() == std::slice::from_ref(p)
                    })
                    .and_then(|(p, _)| name(p).strip_suffix("-USDT-SWAP"));
                match remote::parse(text, context) {
                    Ok(i) => i,
                    Err(e)
                        if e.to_string() == "无法理解指令，请重新描述。"
                            && d.ai_hint_profile().is_some() =>
                    {
                        // Unrecognized text may reach a loopback model only. Its answer is
                        // a clarification, never recursively fed into the order path.
                        let profile = d.ai_hint_profile().context("本机模型未解锁")?;
                        let input=format!("把下一条用户文本归类，只返回以下一个词：持仓、状态、日志、暂停、恢复、开仓、平仓、未知。不要返回数字或操作参数。用户文本：{}",serde_json::to_string(text)?);
                        let (tx, rx) = mpsc::channel();
                        let closed = r.peer.closed.clone();
                        self.active = Some(Active {
                            request: r.clone(),
                            results: rx,
                            remaining: 1,
                            finished: 0,
                            is_trade: false,
                            failure: None,
                        });
                        std::thread::spawn(move || {
                            let result = crate::ai::request(&profile, &input, &closed, |_| {});
                            let _ = tx.send(ResultMsg::Hint(result));
                        });
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        self.receipt(d, r, "解析成功", &serde_json::to_string(&intent)?, None)?;
        if matches!(
            intent,
            Intent::Open { .. } | Intent::Close { .. } | Intent::CloseAll
        ) {
            ensure!(self.pending.is_none(), "另有待确认交易，请先确认或取消");
            ensure!(
                self.last
                    .as_ref()
                    .is_none_or(|(prev, at)| *prev != intent || at.elapsed().as_secs() >= 5),
                "重复指令，已拦截"
            );
            let plan = self.plan(d, ui, intent.clone(), &r.id)?;
            self.last = Some((intent, Instant::now()));
            self.receipt(d, r, "校验通过", &plan.preview, None)?;
            if self.trust {
                return self.submit(d, ui, r, plan);
            }
            let token = link::token()?;
            self.receipt(d, r, "等待确认", &plan.preview, Some(token.clone()))?;
            self.pending = Some(Pending {
                token,
                request: r.clone(),
                plan,
                at: Instant::now(),
            });
            return Ok(());
        }
        if matches!(intent, Intent::Resume) {
            ensure!(
                self.limits.is_some() && self.pending.is_none() && d.prompt.is_none() && !d.busy,
                "请先在主机允许恢复，并处理挂起请求"
            );
            ensure!(
                ui.get_ai_open() && ui.get_ai_tab() == 2 && !d.ai_active(),
                "需主机停留在已授权的 AI 自动交易页"
            );
        }
        if matches!(intent, Intent::Positions) {
            complete_account(d)?;
        }
        self.receipt(d, r, "校验通过", "设备与当前账户匹配", None)?;
        self.valid(d, ui, r)?;
        let result = match intent {
            Intent::Positions => {
                let rows = exposures(d);
                self.memory = if rows.len() == 1 && !d.account.incomplete {
                    Some((rows[0].clone(), Instant::now()))
                } else {
                    None
                };
                pos_text(&rows, self.mode)
            }
            Intent::Status => format!(
                "{} · {} · {}",
                ui.get_scope(),
                if d.ai_active() {
                    "策略运行中"
                } else {
                    "策略未运行"
                },
                self.policy()
            ),
            Intent::Logs => {
                let logs = d.store.remote_history(Some(&r.peer.device), 10)?;
                self.write(d, &r.peer, &r.id, "日志响应", "已返回本设备最近记录")?;
                return r.peer.send(Wire::Receipt {
                    id: r.id.clone(),
                    stage: "执行成功".into(),
                    detail: logs,
                    confirm: None,
                });
            }
            Intent::Pause => {
                if d.ai_active() {
                    d.ai_end(ui, "手机已暂停自动策略")?;
                }
                "自动策略已暂停，不撤销已发出的委托".into()
            }
            Intent::Resume => {
                d.ai_action(ui, "ai-resume", "")?;
                self.resumed = Some(r.clone());
                "已按原有七天授权恢复，不延长授权".into()
            }
            _ => bail!("无法理解指令，请重新描述。"),
        };
        self.next_state = None;
        self.receipt(d, r, "执行成功", &result, None)
    }

    pub(super) fn revoke_for_reset(&mut self) {
        self.account.clear();
    }
    fn progress(&mut self, d: &mut Desk, ui: &MainWindow) -> Result<()> {
        let Some(mut a) = self.active.take() else {
            return Ok(());
        };
        let result = match a.results.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => {
                self.active = Some(a);
                return Ok(());
            }
            Err(_) => {
                if a.is_trade {
                    d.set_busy(ui, false);
                    d.account_at = None;
                    d.sync_at = Instant::now();
                }
                return self.receipt(
                    d,
                    &a.request,
                    "执行失败",
                    "任务中断，回报未确认，请勿重发",
                    None,
                );
            }
        };
        match result {
            ResultMsg::Hint(answer) => {
                let hint = match answer.as_deref().map(str::trim) {
                    Ok("持仓") => "要查看持仓吗？请发送「查看现在持仓」。",
                    Ok("状态") => "要查询策略吗？请发送「查看策略状态」。",
                    Ok("日志") => "要查看历史吗？请发送「查看日志」。",
                    Ok("暂停") => "要暂停交易吗？请发送「暂停自动策略」。",
                    Ok("恢复") => "要恢复已授权策略吗？请发送「恢复策略运行」。",
                    Ok("开仓") => "请明确标的、方向、数量和单位，未执行交易。",
                    Ok("平仓") => "要平掉哪个标的？请明确币种，未执行交易。",
                    _ => "无法理解指令，请重新描述。",
                };
                self.write(d, &a.request.peer, &a.request.id, "本机意图提示", hint)?;
                self.receipt(d, &a.request, "待补充", hint, None)?;
            }
            ResultMsg::Order {
                client,
                submitted,
                result,
            } => {
                a.remaining -= 1;
                let ok = result.is_ok();
                let msg = match result {
                    Ok(msg) => {
                        a.finished += 1;
                        msg
                    }
                    Err(e) => format!(
                        "{e}{}",
                        if submitted {
                            " · 回报待核对，请勿重复下单"
                        } else {
                            ""
                        }
                    ),
                };
                if !ok && a.failure.is_none() {
                    a.failure = Some(msg.clone())
                }
                if !client.is_empty() && (ok || !submitted) {
                    d.store
                        .finish(&client, if ok { "ack" } else { "not-sent" })?;
                }
                self.write(
                    d,
                    &a.request.peer,
                    &a.request.id,
                    "委托结果",
                    &format!("{client} · {msg}"),
                )?;
                if a.remaining == 0 {
                    d.set_busy(ui, false);
                    d.account_at = None;
                    d.sync_at = Instant::now();
                    self.memory = None;
                    self.next_state = None;
                    let msg = a.failure.unwrap_or(msg);
                    let result = format!("已获 {} 笔应答 · {msg} · 请核对成交", a.finished);
                    self.receipt(
                        d,
                        &a.request,
                        if ok { "执行成功" } else { "执行失败" },
                        &result,
                        None,
                    )?;
                    d.note(ui, result);
                } else {
                    if !ok {
                        let _ = self.receipt(d, &a.request, "委托失败", &msg, None);
                    }
                    self.active = Some(a);
                }
            }
        }
        Ok(())
    }
    fn event(&mut self, d: &mut Desk, ui: &MainWindow, e: Event) -> Result<()> {
        match e {
            Event::Emergency(ip, device, id) => {
                self.stop(d, ui, "手机已紧急切断远程服务");
                d.store.remote_log(
                    &device,
                    &ip,
                    &id,
                    "执行成功",
                    "紧急切断 · 已撤销权限并停止监听",
                )?;
                d.note(ui, "手机已紧急切断远程服务");
            }
            Event::Up(peer) => {
                if !peer.live() {
                    return Ok(());
                }
                self.write(d, &peer, "-", "鉴权通过", "WSS · 已连接")?;
                ui.set_rc_status(format!("已连接 · {}", peer.ip).into());
                ui.set_rc_online(true);
                ui.set_rc_show_code(false);
                self.peer = Some(peer);
                self.next_state = None;
            }
            Event::Down(reason) => {
                self.reset_peer(d, ui, &reason);
                ui.set_rc_status(reason.clone().into());
                d.store.remote_log("连接", "-", "-", "网络状态", &reason)?;
                self.history_dirty = true;
            }
            Event::Rejected(ip, device, reason) => {
                d.store.remote_log(&device, &ip, "-", "拒绝连接", &reason)?;
                self.history_dirty = true;
                ui.set_rc_status(reason.into());
            }
            Event::Data(wire, arrived) => {
                let Some(p) = self.peer.clone() else {
                    return Ok(());
                };
                match wire {
                    Wire::Request { id, command } if self.host => {
                        let r = Request {
                            id,
                            peer: p,
                            command,
                            arrived,
                        };
                        ensure!(
                            r.id.len() == 22
                                && r.id
                                    .bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
                            "请求编号错误"
                        );
                        let text = match &r.command {
                            Command::Text(t) => {
                                ensure!(t.len() <= 600, "指令过长");
                                t.clone()
                            }
                            Command::Quick(i) => serde_json::to_string(i)?,
                            Command::Emergency => "紧急切断".to_owned(),
                            Command::Confirm(_) => "确认交易".to_owned(),
                            Command::Cancel(_) => "取消交易".to_owned(),
                        };
                        self.receipt(d, &r, "已收到", &text, None)?;
                        let admission = (|| -> Result<()> {
                            ensure!(self.queue.len() < 16, "指令队列已满，请稍后再试");
                            d.store.remote_once(&r.peer.device, &r.id)
                        })();
                        if let Err(e) = admission {
                            return self.receipt(d, &r, "执行失败", &e.to_string(), None);
                        }
                        self.queue.push_back(r);
                    }
                    Wire::Receipt {
                        id,
                        stage,
                        detail,
                        confirm,
                    } if !self.host => {
                        self.write(d, &p, &id, &stage, &detail)?;
                        if stage == "紧急切断" {
                            self.stop(d, ui, &detail);
                            return Ok(());
                        }
                        if let Some(token) = confirm {
                            ui.set_rc_confirm(detail.clone().into());
                            self.phone_confirm = Some((token, id, Instant::now()));
                        } else if self
                            .phone_confirm
                            .as_ref()
                            .is_some_and(|(_, key, _)| *key == id)
                        {
                            self.phone_confirm = None;
                            ui.set_rc_confirm("".into());
                        }
                        ui.set_rc_result(format!("{stage} · {detail}").into());
                    }
                    Wire::State {
                        scope,
                        strategy,
                        positions,
                        policy,
                    } if !self.host => Self::display(ui, scope, strategy, positions, policy),
                    _ => bail!("不支持的指令类型"),
                }
            }
        }
        Ok(())
    }
    pub(super) fn pump(&mut self, d: &mut Desk, ui: &MainWindow) -> Result<()> {
        if let Err(e) = self.pump_pairing(d, ui) {
            self.clear_pairing(ui);
            ui.set_rc_status(e.to_string().into());
            d.store
                .remote_log("本机", "-", "-", "配对未完成", "未建立远程控制连接")?;
            self.history_dirty = true;
        }
        if self.host
            && (self.mode != ui.get_mode() || d.identity().ok().as_ref() != Some(&self.account))
        {
            self.stop(d, ui, "账户已切换，远程已关闭");
        }
        if !d.ai_active() {
            self.resumed = None;
        }
        self.progress(d, ui)?;
        for _ in 0..20 {
            let Some(link) = &self.link else { break };
            match link.rx.try_recv() {
                Ok(e) => self.event(d, ui, e)?,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.stop(d, ui, "连接线程已停止");
                    break;
                }
            }
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.at.elapsed().as_secs() >= 30)
        {
            let p = self.pending.take().unwrap();
            self.receipt(d, &p.request, "执行失败", "二次确认超时，未下单", None)?;
        }
        if self
            .phone_confirm
            .as_ref()
            .is_some_and(|(_, _, t)| t.elapsed().as_secs() >= 30)
        {
            self.phone_confirm = None;
            ui.set_rc_confirm("".into());
        }
        if self.active.is_none() {
            if let Some(req) = self.queue.pop_front() {
                if let Err(e) = self.handle(d, ui, &req) {
                    d.note(ui, format!("远程拦截 · {e}"));
                    self.receipt(d, &req, "执行失败", &e.to_string(), None)?;
                }
            }
        }
        if self.host && self.next_state.is_none_or(|t| Instant::now() >= t) {
            self.local_state(d, ui);
            if let Some(p) = self.peer.as_ref().filter(|p| p.live()) {
                p.send(state(d, ui, self.policy()))?;
            }
            self.next_state = Some(Instant::now() + Duration::from_secs(5));
        }
        if self.history_dirty && ui.get_rc_open() {
            ui.set_rc_history(d.store.remote_history(None, 40)?.into());
            self.history_dirty = false;
        }
        Ok(())
    }
}

impl Leg {
    fn operation(&self, leverage: u32) -> Operation {
        let p = &self.position;
        if self.close {
            return Operation::Close(p.id.clone(), Some(p.qty));
        }
        Operation::Open(Order {
            id: 0,
            market: p.market.clone(),
            qty: p.qty,
            long: p.long,
            leverage,
            kind: Kind::Swap,
            limit: None,
            tp: None,
            sl: None,
            high_leverage: false,
            cross: false,
        })
    }
    fn send(
        &self,
        session: &Session,
        peer: &Peer,
        deadline: Instant,
        leverage: u32,
        client: &str,
        submitted: &mut bool,
    ) -> Result<String> {
        let live = || ensure_live(session, peer, deadline);
        live()?;
        let account = session.account()?;
        ensure!(!account.incomplete, "主机无法核对完整持仓");
        let pos = &self.position;
        if self.close {
            ensure!(account.exposure.contains(pos), "持仓已变化，已拒绝平仓");
        } else {
            ensure!(
                !account.exposure.iter().any(|p| p.market == pos.market)
                    && !account.orders.iter().any(|o| o.title == name(pos)),
                "已有同标的持仓或委托"
            );
        }
        let verify = || -> Result<()> {
            live()?;
            let price = if session.mode >= 2 {
                market::protection_quote(name(pos), pos.qty)?.0
            } else {
                market::latest_swap_price(name(pos))?
            };
            ensure!(
                price > D::ZERO && (price - self.price).abs() <= self.price * D::new(5, 3),
                "提交前报价偏离超过 0.5%，已停止"
            );
            live()
        };
        session.send_order(
            &self.operation(leverage),
            client,
            submitted,
            None,
            Some(&verify),
        )
    }
}
fn ensure_live(session: &Session, peer: &Peer, deadline: Instant) -> Result<()> {
    ensure!(
        peer.live() && Instant::now() < deadline && !session.expired() && session.can_trade(),
        "已断开、超时或交易权限失效，未提交"
    );
    Ok(())
}

#[cfg(test)]
pub(super) fn exercise(d: &mut Desk, ui: &MainWindow, snap: &dyn Fn(&str)) {
    use slint::{ComponentHandle, LogicalSize};
    use std::net::TcpListener;
    fn step(d: &mut Desk, ui: &MainWindow) {
        let mut ctrl = std::mem::take(&mut d.remote);
        ctrl.pump(d, ui).unwrap();
        d.remote = ctrl;
    }
    fn request(
        d: &mut Desk,
        ui: &MainWindow,
        phone: &Link,
        p: &Peer,
        id: &str,
        cmd: Command,
        last: &str,
    ) -> (String, Option<String>) {
        p.send(Wire::Request {
            id: id.into(),
            command: cmd,
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut stages = vec![];
        loop {
            step(d, ui);
            while let Ok(e) = phone.rx.try_recv() {
                if let Event::Data(
                    Wire::Receipt {
                        id: returned,
                        stage,
                        detail,
                        confirm,
                    },
                    _,
                ) = e
                {
                    if returned == id {
                        stages.push(stage.clone());
                        if stage == last {
                            assert_eq!(stages.first().unwrap(), "已收到");
                            if last == "等待确认" {
                                assert_eq!(stages, ["已收到", "解析成功", "校验通过", "等待确认"])
                            }
                            return (detail, confirm);
                        }
                    }
                }
            }
            assert!(
                Instant::now() < deadline,
                "missing {last} stages={stages:?}, status={}",
                ui.get_rc_status()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let previous = d.book.clone();
    d.book = Book::default();
    d.account = Account::default();
    assert!(d.session.is_none());
    ui.set_mode(0);
    ui.set_scope("本地模拟".into());
    d.ticks.insert(
        0,
        vec![Tick {
            key: "0:BTC-USDT-SWAP".into(),
            label: "BTC/USDT".into(),
            price: D::from(2000),
            change: 0.,
            volume: 0.,
            units: None,
            source: 0,
        }],
    );
    d.received.insert(0, Instant::now());
    ui.window().set_size(LogicalSize::new(390., 844.));
    d.action(ui, "rc-open", "").unwrap();
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .to_string();
    let device = link::device().unwrap();
    ui.set_rc_allowed(device.clone().into());
    ui.set_rc_addr(addr.clone().into());
    snap("remote-setup");
    d.action(ui, "rc-start", "").unwrap();
    let phone = link::connect(link::address(&addr).unwrap(), &device, &ui.get_rc_code()).unwrap();
    let Event::Up(peer) = phone.rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("mobile must connect")
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ui.get_rc_online() {
        step(d, ui);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20))
    }
    let req = |d: &mut Desk, cmd: Command, stage: &str| {
        request(d, ui, &phone, &peer, &link::token().unwrap(), cmd, stage)
    };
    let txt = |s: &str| Command::Text(s.to_owned());
    let open = "开一个 BTC 多单，数量 0.01 币";
    assert!(req(d, txt(open), "执行失败").0.contains("未允许"));
    ui.set_rc_single("25".into());
    ui.set_rc_daily("45".into());
    ui.set_rc_leverage("1".into());
    assert!(d.action(ui, "rc-arm", "").is_err());
    ui.set_rc_danger("允许交易".into());
    d.action(ui, "rc-arm", "").unwrap();
    assert!(d.action(ui, "rc-trust", "").is_err());
    snap("remote-host");
    assert!(req(d, txt("开 BTC 多单，数量 0.1 币"), "执行失败")
        .0
        .contains("单笔"));
    assert!(req(d, txt("开 BTC 多单，数量 1 张"), "执行失败")
        .0
        .contains("当前账户"));
    assert!(req(d, txt("把它平掉"), "执行失败").0.contains("哪一个"));
    let (_, confirm) = req(d, txt(open), "等待确认");
    assert!(d.book.positions.is_empty());
    assert!(req(d, Command::Confirm("wrong".into()), "执行失败")
        .0
        .contains("令牌"));
    let id = link::token().unwrap();
    let ok = Command::Confirm(confirm.unwrap());
    request(d, ui, &phone, &peer, &id, ok.clone(), "执行成功");
    assert_eq!(d.book.positions.len(), 1);
    assert!(request(d, ui, &phone, &peer, &id, ok, "执行失败")
        .0
        .contains("已收到过"));
    let (result, _) = req(d, txt("查看现在持仓"), "执行成功");
    assert!(result.contains("BTC-USDT-SWAP"));
    let (_, confirm) = req(d, txt("把它平掉"), "等待确认");
    assert_eq!(d.book.positions.len(), 1);
    req(d, Command::Confirm(confirm.unwrap()), "执行成功");
    assert!(d.book.positions.is_empty());
    d.remote.last = None;
    assert!(req(d, txt(open), "执行失败").0.contains("单日"));
    assert!(req(d, Command::Quick(Intent::Resume), "执行失败")
        .0
        .contains("授权"));
    req(d, Command::Quick(Intent::Pause), "执行成功");
    ui.set_rc_danger("同意免确认".into());
    d.action(ui, "rc-trust", "").unwrap();
    req(d, txt("开 BTC 多单，数量 0.001 币"), "执行成功");
    assert_eq!(d.book.positions.len(), 1);
    d.action(ui, "rc-trust", "").unwrap();
    req(d, Command::Quick(Intent::CloseAll), "等待确认");
    d.remote.pending.as_mut().unwrap().at -= Duration::from_secs(35);
    step(d, ui);
    assert!(d.remote.pending.is_none());
    assert_eq!(d.book.positions.len(), 1);
    let log = d.store.remote_history(Some(&device), 200).unwrap();
    for word in [
        "127.0.0.1",
        "把它平掉",
        "解析成功",
        "执行成功",
        "校验通过",
        "等待确认",
        "风控通过",
        "单日",
        "确认超时",
    ] {
        assert!(log.contains(word), "{word}")
    }
    assert!(!log.contains(ui.get_rc_code().as_str()));
    peer.send(Wire::Request {
        id: link::token().unwrap(),
        command: Command::Emergency,
    })
    .unwrap();
    let limit = Instant::now() + Duration::from_secs(4);
    while d.remote.link.is_some() {
        step(d, ui);
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(25))
    }
    assert!(d.remote.limits.is_none());
    assert!(!ui.get_rc_active());
    assert!(d
        .store
        .remote_history(Some(&device), 10)
        .unwrap()
        .contains("紧急切断"));
    ui.set_flash("".into());
    assert!(ui.get_rc_code().is_empty());

    // Use the same host actions as the UI. No account data before explicit approval.
    let pairing_addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .to_string();
    let new_phone = link::device().unwrap();
    let short = link::pair::digits().unwrap();
    ui.set_rc_addr(pairing_addr.clone().into());
    ui.set_rc_addresses(model(vec![]));
    d.action(ui, "rc-method", "1").unwrap();
    ui.set_rc_digits("123".into());
    assert!(d.action(ui, "rc-pair", "listen").is_err());
    ui.set_rc_digits(short.as_str().into());
    d.action(ui, "rc-pair", "listen").unwrap();
    assert!(ui.get_rc_pairing() && ui.get_rc_digits().is_empty());
    let job = link::pair::phone(
        link::address(&pairing_addr).unwrap(),
        short.clone(),
        new_phone.clone(),
        Instant::now() + link::pair::LIFETIME,
    )
    .unwrap();
    let limit = Instant::now() + Duration::from_secs(10);
    while ui.get_rc_candidate().is_empty() {
        step(d, ui);
        assert!(Instant::now() < limit, "{}", ui.get_rc_status());
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(ui.get_rc_candidate().contains(&new_phone));
    assert!(!ui.get_rc_armed() && !ui.get_rc_active());
    assert!(d.action(ui, "rc-arm", "").is_err());
    ui.set_flash("".into());
    snap("pair-approve");
    d.action(ui, "rc-pair", "approve").unwrap();
    let link::pair::Progress::Ready {
        link: peer_link, ..
    } = job.rx.recv_timeout(Duration::from_secs(6)).unwrap()
    else {
        panic!("desktop did not accept pairing")
    };
    let limit = Instant::now() + Duration::from_secs(6);
    while !ui.get_rc_online() {
        step(d, ui);
        assert!(Instant::now() < limit, "{}", ui.get_rc_status());
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!ui.get_rc_armed() && !ui.get_rc_trust() && !ui.get_rc_pairing());
    assert_eq!(ui.get_rc_allowed(), new_phone.as_str());
    assert!(!d
        .store
        .remote_history(None, 40)
        .unwrap()
        .contains(short.as_str()));
    d.action(ui, "rc-cut", "").unwrap();
    drop(peer_link);
    ui.set_flash("".into());
    // Render a disconnected, non-secret fixture, never a usable pairing credential.
    ui.set_rc_addr("100.80.1.2:8443".into());
    ui.set_rc_method(0);
    ui.set_rc_pairing(true);
    ui.set_rc_seconds(120);
    ui.set_rc_qr(link::pair::qr("OKX-PAIR-1|100.80.1.2:8443|demo-preview-invalid").unwrap());
    ui.set_rc_status("请用手机应用扫码".into());
    ui.window().set_size(LogicalSize::new(1240., 810.));
    snap("pair-qr");
    d.action(ui, "rc-pair", "cancel").unwrap();
    assert_eq!(ui.get_rc_qr().size().width, 0);
    ui.window().set_size(LogicalSize::new(390., 844.));
    ui.set_desktop(false);
    d.action(ui, "rc-role", "host").unwrap();
    assert!(ui.get_rc_host());
    snap("phone-host");
    d.action(ui, "rc-role", "client").unwrap();
    assert!(!ui.get_rc_host() && ui.get_rc_method() == 0 && ui.get_rc_addr().is_empty());
    ui.set_rc_addr("100.80.1.2:8443".into());
    ui.set_rc_status("未连接".into());
    d.action(ui, "rc-method", "0").unwrap();
    snap("remote-pair");
    d.action(ui, "rc-method", "1").unwrap();
    d.action(ui, "rc-pair", "digits").unwrap();
    assert!(link::pair::valid_digits(&ui.get_rc_digits()));
    ui.set_rc_digits("01234567".into());
    snap("pair-digits");
    d.action(ui, "rc-close", "").unwrap();
    assert!(ui.get_rc_digits().is_empty() && !ui.get_rc_pairing());
    d.action(ui, "rc-open", "").unwrap();
    d.action(ui, "rc-method", "2").unwrap();
    snap("pair-manual");
    ui.set_rc_active(true);
    ui.set_rc_online(true);
    ui.set_rc_status("已连接 · 100.80.1.2".into());
    Control::display(
        ui,
        "本地模拟".into(),
        "自动策略未运行".into(),
        result,
        "安全模式 · 交易需确认 · 逐仓 1×".into(),
    );
    ui.set_rc_result("执行成功 · 已查询持仓".into());
    snap("remote-phone");
    ui.set_rc_confirm(
        "本地模拟 · 市价 · 1 笔 · 预占 20.1 USDT\n平多 BTC-USDT-SWAP   0.01 币".into(),
    );
    snap("remote-confirm");
    ui.window().set_size(LogicalSize::new(320., 568.));
    snap("remote-small");
    ui.window().set_size(LogicalSize::new(951., 669.));
    snap("remote-wide");
    d.action(ui, "rc-cut", "").unwrap();
    d.action(ui, "rc-close", "").unwrap();
    d.persist(previous).unwrap();
}
