//! Private device-to-device accounts. Only the current owner runs the simulator.
mod account;
mod network;
#[cfg(test)]
mod tests;

use self::account::{Access, Account, Image, Preferences, State};
use super::*;
use crate::{
    remote::{link, scanner::Scanner},
    PersonalInfo,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use serde::{Deserialize, Serialize};
use std::net::SocketAddrV4;
use zeroize::Zeroizing;

const READ_ONLY: &str = "另一台设备持有交易权，当前账本只读";
const NEED_LOGIN: &str = "请先登录本地账号";
const BUSY: &str = "请先退出联网账户、停止自动交易和远程控制";
pub(super) const LOCKED: &str = "共享账本不能用单机快照恢复或重置";

#[derive(Default)]
pub(super) struct Personal {
    active: Option<Account>,
    exists: bool,
    channel: network::Channel,
    scanner: Option<(Scanner, Instant)>,
    error: String,
    network_error: bool,
    applied: Option<Preferences>,
}
impl Preferences {
    fn blank() -> Self {
        Self {
            stars: Default::default(),
            indicators: Indicators::default(),
            language: 0,
            light: false,
            currency: 0,
            units: [0; 5],
        }
    }
    fn local_units(s: &Store) -> [i32; 5] {
        std::array::from_fn(|i| {
            s.get::<i32>(&format!("order-unit-0-{i}"))
                .ok()
                .flatten()
                .filter(|&n| ticket::supports_unit(i as i32, n))
                .unwrap_or(0)
        })
    }
}
impl Personal {
    pub(super) fn updating_blocked(&self) -> bool {
        self.scanner.is_some() || self.channel.pairing() || self.active.as_ref().is_some_and(|a|a.state.handing_over || a.state.pending())
    }
    pub fn active(&self) -> bool {
        self.active.is_some()
    }
    pub fn writer(&self) -> bool {
        self.active.as_ref().is_none_or(|a| a.state.writer())
    }
    pub fn can_write(&self) -> Result<()> {
        ensure!(self.writer(), READ_ONLY);
        Ok(())
    }
    pub fn identity(&self) -> Option<String> {
        self.active
            .as_ref()
            .map(|a| format!("personal:{}:{}", a.state.image.id, a.state.image.turn))
    }
    pub fn units(&self) -> Option<[i32; 5]> {
        self.active.as_ref().map(|a| a.state.image.prefs.units)
    }
    pub fn save_book(&mut self, s: &Store, b: &Book) -> Result<()> {
        if let Some(a) = &mut self.active {
            let prefs = a.state.image.prefs.clone();
            a.update(s, b, &prefs)
        } else {
            s.set("book", b)
        }
    }
    pub fn stop(&mut self, s: &Store) -> Result<()> {
        self.scanner = None;
        self.channel.reset("同步已暂停");
        if let Some(a) = &mut self.active {
            let mut state = a.state.clone();
            state.paused = true;
            a.save(s, state)?;
        }
        Ok(())
    }
    fn status(&self) -> PersonalInfo {
        let mut info = PersonalInfo {
            exists: self.exists,
            pairing: self.channel.pairing() || self.scanner.is_some(),
            online: self.channel.connected(),
            ready: self.channel.confirmed > 0,
            candidate: self.channel.candidate().into(),
            device: self.channel.joining_id().into(),
            note: self.channel.status.clone().into(),
            error: self.error.clone().into(),
            ..Default::default()
        };
        if let Some(a) = &self.active {
            let s = &a.state;
            info.active = true;
            info.host = s.host();
            info.paired = s.access.is_some();
            info.owner = s.writer();
            info.sending = s.handing_over;
            info.paused = s.paused;
            info.name = a.name().into();
            info.revision = s.image.revision.to_string().into();
            info.address = s.address_field().into();
            let at = s.last_sync.max(self.channel.last_sync);
            if at > 0 {
                info.last = time_label(at).into();
            }
            if s.paused {
                info.note = "同步已暂停".into();
            }
            if s.handing_over {
                info.note = "交易权已冻结，等待对端确认接收".into();
            }
            if s.pending() && !info.pairing {
                info.note = "等待电脑发送账本".into();
            }
        }
        info
    }
}
impl Desk {
    fn personal_allowed(&self, ui: &MainWindow) -> bool {
        self.session.is_none()
            && !self.busy
            && !self.ai_active()
            && !self.remote.updating_blocked()
            && self.prompt.is_none()
            && !ui.get_ai_open()
            && !ui.get_rc_open()
    }

    fn capture_preferences(&self, ui: &MainWindow) -> Preferences {
        Preferences {
            stars: self.stars.iter().cloned().collect(),
            indicators: self.indicators.clone(),
            language: ui.get_language(),
            light: ui.get_light(),
            currency: ui.get_currency(),
            units: self
                .personal
                .units()
                .unwrap_or_else(|| Preferences::local_units(&self.store)),
        }
    }
    pub(super) fn personal_settings(&mut self, ui: &MainWindow, action: &str) -> Result<()> {
        if !self.personal.active() {
            return Ok(());
        }
        if !self.personal.writer() {
            self.note(ui, "本机偏好临时生效，共享偏好请在交易端修改");
            return Ok(());
        }
        let mut prefs = self.capture_preferences(ui);
        if action == "order-unit" && ui.get_mode() == 0 {
            let i = ui.get_source() as usize;
            *prefs.units.get_mut(i).context("请选择市场")? = ui.get_order_unit();
        }
        if let Some(a) = &mut self.personal.active {
            a.update(&self.store, &self.book, &prefs)?;
        }
        Ok(())
    }

    pub(super) fn personal_init(&mut self, ui: &MainWindow) -> Result<()> {
        self.personal.exists = Account::exists(&self.store)?;
        if self.personal.exists && self.store.login_file().exists() {
            match Account::load(&self.store, None) {
                Ok(a) => {
                    self.personal.active = Some(a);
                    self.apply_account(ui, true)?;
                }
                Err(_) => self.personal.error = "自动登录失效，请输入账号密码".into(),
            }
        }
        self.personal_render(ui);
        Ok(())
    }

    fn apply_account(&mut self, ui: &MainWindow, switching: bool) -> Result<()> {
        let prefs = if let Some(a) = self.personal.active.as_ref() {
            if switching || a.state.pending() {
                ui.set_personal_addr(a.state.address_field().into());
            }
            self.book = a.state.image.book.clone();
            a.state.image.prefs.clone()
        } else {
            self.book = self.store.get("book")?.context("账本不存在")?;
            Preferences {
                stars: self.store.get("stars")?.unwrap_or_default(),
                indicators: self
                    .store
                    .get::<Indicators>("chart-indicators")?
                    .filter(Indicators::valid)
                    .unwrap_or_default(),
                light: self.store.get("light")?.unwrap_or(false),
                language: self
                    .store
                    .get::<i32>("language")?
                    .unwrap_or_default()
                    .clamp(0, 3),
                currency: self
                    .store
                    .get::<i32>("quote")?
                    .unwrap_or_default()
                    .clamp(0, 2),
                units: Preferences::local_units(&self.store),
            }
        };
        // Frequent mark updates must not reset the other device's local UI.
        if switching || self.personal.applied.as_ref() != Some(&prefs) {
            self.stars = prefs.stars.iter().cloned().collect();
            self.indicators = prefs.indicators.clone();
            ui.set_language(prefs.language);
            self.updater.labels(ui);
            ui.set_light(prefs.light);
            ui.set_currency(prefs.currency);
            self.show_indicators(ui);
            self.plot(ui);
            self.personal.applied = Some(prefs);
        }
        if switching && self.session.is_none() {
            Self::clear_order(ui);
            ui.set_limit_order(false);
            ui.set_account_search("".into());
            ui.set_show_archives(false);
            self.archives.clear();
            self.refresh_at = Instant::now();
            self.sample_at = Instant::now() + Duration::from_secs(300);
        }
        if self.session.is_none() && (switching || ui.get_quantity().is_empty()) {
            self.restore_unit(ui);
        }
        self.personal_render(ui);
        self.render(ui);
        Ok(())
    }

    pub(super) fn personal_render(&self, ui: &MainWindow) {
        let info = self.personal.status();
        if self.session.is_none() {
            let scope = if !info.active {
                "本地模拟"
            } else if info.owner {
                "同步模拟 · 可交易"
            } else {
                "同步模拟 · 只读"
            };
            if ui.get_scope() != scope {
                ui.set_scope(scope.into());
            }
        }
        if (!info.pairing || !info.candidate.is_empty()) && ui.get_personal_qr().size().width > 0 {
            ui.set_personal_qr(Default::default());
        }
        if ui.get_personal_info() != info {
            ui.set_personal_info(info);
        }
    }
    pub(super) fn personal_pump(&mut self, ui: &MainWindow) {
        if !self.personal.active()
            && !self.personal.channel.pairing()
            && self.personal.scanner.is_none()
        {
            return;
        }
        let before = self.personal.identity();
        let res = (|| -> Result<bool> {
            if let Some((reader, until)) = &self.personal.scanner {
                ensure!(
                    Instant::now() < *until && self.personal_allowed(ui),
                    "扫码已超时或取消"
                );
                if let Some(code) = reader.poll()? {
                    self.personal.scanner = None;
                    self.join_personal(ui, &code)?;
                } else {
                    return Ok(false);
                }
            }
            let allow = self.personal_allowed(ui);
            self.personal
                .channel
                .poll(&self.store, &mut self.personal.active, allow)
        })();
        match res {
            Ok(true) => {
                self.personal.exists = true;
                self.personal.error.clear();
                let switching = before != self.personal.identity();
                if switching && self.session.is_none() {
                    self.ai_leave(ui);
                    let mut remote = std::mem::take(&mut self.remote);
                    if remote.updating_blocked() {
                        remote.stop(self, ui, "本地账号交易权已变更");
                    }
                    self.remote = remote;
                }
                if let Err(e) = self.apply_account(ui, switching) {
                    self.personal.error = e.to_string();
                }
            }
            Ok(false) => {
                if self.personal.channel.connected() && self.personal.network_error {
                    self.personal.error.clear();
                    self.personal.network_error = false;
                }
            }
            Err(e) => {
                self.personal.network_error = true;
                self.personal.scanner = None;
                self.personal.channel.reset(&e.to_string());
                self.personal.channel.backoff();
                self.personal.error = e.to_string();
                ui.set_personal_pass("".into());
            }
        }
        self.personal_render(ui);
    }

    fn join_personal(&mut self, ui: &MainWindow, text: &str) -> Result<()> {
        let pass = Zeroizing::new(ui.get_personal_pass().to_string());
        ui.set_personal_pass("".into());
        let pending = self.personal.active.as_ref();
        let name = pending
            .map(|a| a.name().to_string())
            .unwrap_or_else(|| ui.get_personal_name().trim().to_string());
        self.personal
            .channel
            .join(text.trim(), name, pass, ui.get_personal_remember(), pending)
    }
    pub(super) fn personal_action(&mut self, ui: &MainWindow, arg: &str) -> Result<()> {
        if arg != "open" {
            self.personal.network_error = false;
            self.personal.error.clear();
        }
        let result = self.personal_step(ui, arg);
        if let Err(e) = result {
            ui.set_personal_pass("".into());
            self.personal.error = e.to_string();
        }
        self.personal_render(ui);
        Ok(())
    }
    fn personal_step(&mut self, ui: &MainWindow, arg: &str) -> Result<()> {
        if arg == "open" {
            ensure!(
                self.prompt.is_none() && !ui.get_rc_open() && !ui.get_ai_open(),
                BUSY
            );
            ui.set_personal_open(true);
            if let Some(a) = &self.personal.active {
                ui.set_personal_addr(a.state.address_field().into());
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            if ui.get_personal_addr().is_empty() {
                let mut addrs: Vec<_> = if_addrs::get_if_addrs()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|i| {
                        let std::net::IpAddr::V4(ip) = i.ip() else {
                            return None;
                        };
                        let addr = SocketAddrV4::new(ip, 8444);
                        (!ip.is_loopback() && link::address(&addr.to_string()).is_ok())
                            .then_some(addr)
                    })
                    .collect();
                addrs.sort_by_key(|a| (a.ip().is_private(), *a.ip()));
                if let Some(a) = addrs.first() {
                    ui.set_personal_addr(a.to_string().into());
                }
            }
            return Ok(());
        }
        ensure!(ui.get_personal_open(), "请先打开本地账号");
        if matches!(arg, "back" | "cancel") {
            if self.personal.scanner.take().is_some() || self.personal.channel.pairing() {
                self.personal.channel.reset("配对已取消");
            }
            ui.set_personal_pass("".into());
            if arg == "back" {
                ui.set_personal_open(false);
            }
            return Ok(());
        }
        if arg == "pause" {
            ui.set_personal_pass("".into());
            return self.personal.stop(&self.store);
        }
        ensure!(self.personal_allowed(ui), BUSY);
        let name = ui.get_personal_name().trim().to_string();
        let pass = Zeroizing::new(ui.get_personal_pass().to_string());
        if arg != "scan" {
            ui.set_personal_pass("".into());
        }
        let remember = ui.get_personal_remember();
        if arg == "approve" {
            return self
                .personal
                .channel
                .approve(self.personal.active.as_ref().context(NEED_LOGIN)?);
        }
        ensure!(
            !self.personal.channel.pairing() && self.personal.scanner.is_none(),
            "请先取消配对"
        );
        match arg {
            "create" | "login" => {
                ensure!(!self.personal.active(), "请先退出本地账号");
                let a = if arg == "create" {
                    // Loopback marks an unconfigured address. No listener is started at signup.
                    let address = if ui.get_personal_addr().trim().is_empty() {
                        SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 8444)
                    } else {
                        link::address(&ui.get_personal_addr())?
                    };
                    let image = Image {
                        id: link::token()?,
                        turn: 0,
                        revision: 1,
                        book: self.book.clone(),
                        prefs: self.capture_preferences(ui),
                    };
                    let state = State {
                        image,
                        address,
                        private: Some(link::generate_identity()?),
                        access: None,
                        handing_over: false,
                        last_sync: 0,
                        paused: false,
                    };
                    Account::create(&self.store, name, &pass, state)?
                } else {
                    Account::load(&self.store, Some((&name, &pass)))?
                };
                self.personal.exists = true;
                if remember {
                    a.remember(&self.store)?
                } else {
                    Account::forget(&self.store)?
                }
                ui.set_personal_addr(a.state.address_field().into());
                self.personal.active = Some(a);
                self.personal.channel.reset("已登录本地账号");
                self.ai_leave(ui);
                self.apply_account(ui, true)?;
            }
            "scan" => {
                if let Some(a) = self.personal.active.as_ref() {
                    ensure!(a.state.pending(), "该账号已有绑定设备");
                    Account::load(&self.store, Some((a.name(), &pass)))?;
                } else {
                    ensure!(!self.personal.exists, "本机已有账号，请先登录");
                    ensure!(
                        !name.is_empty() && pass.chars().count() >= 8,
                        "请先填写电脑上的账号和密码"
                    );
                }
                self.personal.scanner =
                    Some((Scanner::open()?, Instant::now() + Duration::from_secs(120)));
                self.personal.channel.reset("请扫描电脑上的账号二维码");
            }
            "invite" => {
                let a = self.personal.active.as_ref().context(NEED_LOGIN)?;
                Account::load(&self.store, Some((a.name(), &pass)))?;
                let address =
                    link::address(&ui.get_personal_addr()).context("请填写手机可访问的私网地址")?;
                ensure!(!address.ip().is_loopback(), "请填写手机可访问的私网地址");
                let a = self.personal.active.as_mut().context(NEED_LOGIN)?;
                if address != a.state.address || a.state.paused {
                    let mut next = a.state.clone();
                    next.address = address;
                    next.paused = false;
                    a.save(&self.store, next)?;
                }
                let text = self.personal.channel.host(a, &pass)?;
                ui.set_personal_qr(link::pair::qr(&text)?);
            }
            "handover" => {
                let a = self.personal.active.as_mut().context(NEED_LOGIN)?;
                ensure!(
                    self.personal.channel.connected() && self.personal.channel.confirmed > 0,
                    "请先等待两端连接并完成同步"
                );
                Account::load(&self.store, Some((a.name(), &pass)))?;
                let mut next = a.state.clone();
                next.image.book = self.book.clone();
                next.transfer()?;
                a.save(&self.store, next)?;
                self.personal.channel.refresh();
                self.ai_leave(ui);
                self.apply_account(ui, true)?;
            }
            "resume" | "address" => {
                let a = self.personal.active.as_mut().context(NEED_LOGIN)?;
                let mut next = a.state.clone();
                let address = link::address(&ui.get_personal_addr())?;
                ensure!(!address.ip().is_loopback(), "请填写手机可访问的私网地址");
                next.address = address;
                next.paused = false;
                a.save(&self.store, next)?;
                self.personal.channel.reset(if a.state.access.is_some() {
                    "正在连接"
                } else {
                    "已登录本地账号"
                });
            }
            "logout" => {
                let a = self.personal.active.as_ref().context(NEED_LOGIN)?;
                ensure!(!a.state.handing_over, "请先等待交易权交接完成");
                Account::forget(&self.store)?;
                self.personal.channel.reset("");
                self.personal.active = None;
                self.ai_leave(ui);
                self.apply_account(ui, true)?;
            }
            _ => bail!("未知操作"),
        }
        Ok(())
    }
}
