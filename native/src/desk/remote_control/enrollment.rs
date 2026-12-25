//! Single-use camera / numeric pairing. A pairing attempt can never carry commands.
use super::*;
use crate::remote::{link::pair, scanner::Scanner};
use std::net::SocketAddrV4;
use zeroize::Zeroizing;

pub(super) enum Enrollment {
    Scan(Scanner, Instant),
    Digits(Zeroizing<String>, Instant),
    Waiting {
        job: pair::Job,
        addr: SocketAddrV4,
        account: Option<(String, i32)>,
        candidate: Option<(String, String)>,
    },
}

impl Control {
    pub(super) fn suggest_addresses(&self, ui: &MainWindow) {
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        if self.link.is_none() && ui.get_rc_host() {
            let mut choices = if_addrs::get_if_addrs()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|i| {
                    let std::net::IpAddr::V4(ip) = i.ip() else {
                        return None;
                    };
                    let addr = SocketAddrV4::new(ip, 8443);
                    (!ip.is_loopback() && link::address(&addr.to_string()).is_ok()).then_some(addr)
                })
                .collect::<Vec<_>>();
            choices.sort_by_key(|a| (a.ip().is_private(), *a.ip()));
            choices.dedup();
            if ui.get_rc_addr().is_empty() {
                if let Some(a) = choices.first() {
                    ui.set_rc_addr(a.to_string().into());
                }
            }
            ui.set_rc_addresses(model(
                choices
                    .iter()
                    .take(3)
                    .map(|a| a.to_string().into())
                    .collect(),
            ));
        }
        #[cfg(any(target_os = "ios", target_os = "android"))]
        let _ = ui;
    }
    pub(super) fn clear_pairing(&mut self, ui: &MainWindow) {
        self.enrollment = None;
        ui.set_rc_qr(Default::default());
        ui.set_rc_digits("".into());
        ui.set_rc_candidate("".into());
        ui.set_rc_pairing(false);
        ui.set_rc_seconds(0);
        ui.set_rc_waiting(false);
    }
    fn join(
        &mut self,
        ui: &MainWindow,
        addr: SocketAddrV4,
        secret: Zeroizing<String>,
        deadline: Instant,
    ) -> Result<()> {
        ensure!(Instant::now() < deadline, "配对码已过期，请重新生成");
        let job = pair::phone(addr, secret, self.device.clone(), deadline)?;
        self.enrollment = Some(Enrollment::Waiting {
            job,
            addr,
            account: None,
            candidate: None,
        });
        ui.set_rc_addr(addr.to_string().into());
        ui.set_rc_digits("".into());
        ui.set_rc_waiting(true);
        ui.set_rc_status("正在请求配对，请在电脑核对设备标识并确认".into());
        Ok(())
    }
    pub(super) fn pair_action(&mut self, d: &mut Desk, ui: &MainWindow, arg: &str) -> Result<()> {
        ensure!(self.link.is_none() && ui.get_rc_open(), "请先关闭连接");
        if arg == "cancel" {
            self.clear_pairing(ui);
            ui.set_rc_status("已取消配对".into());
            return Ok(());
        }
        if arg == "approve" {
            let Some(Enrollment::Waiting {
                job,
                account: Some((id, mode)),
                candidate: Some(_),
                ..
            }) = &mut self.enrollment
            else {
                bail!("没有待确认设备")
            };
            ensure!(
                *id == d.identity()? && *mode == ui.get_mode() && !d.busy,
                "账户已变更或正在同步，请重新配对"
            );
            job.approve()?;
            ui.set_rc_candidate("".into());
            ui.set_rc_status("已确认，正在建立加密连接".into());
            return Ok(());
        }
        if arg == "join" {
            let addr = link::address(&ui.get_rc_addr())?;
            let Some(Enrollment::Digits(code, until)) = &self.enrollment else {
                bail!("请先生成数字码")
            };
            return self.join(ui, addr, code.clone(), *until);
        }
        ensure!(
            self.active.is_none() && !d.busy && self.enrollment.is_none(),
            "请等待上一次操作完成"
        );
        let deadline = Instant::now() + pair::LIFETIME;
        ui.set_rc_secret("".into());
        match arg {
            "qr" | "listen" if ui.get_rc_host() && ui.get_rc_can_host() => {
                let addr = link::address(&ui.get_rc_addr())?;
                let id = d.identity()?;
                let secret = if arg == "qr" {
                    ensure!(!addr.ip().is_loopback(), "请填写手机可访问的私网地址");
                    Zeroizing::new(link::token()?)
                } else {
                    let s = Zeroizing::new(ui.get_rc_digits().trim().to_string());
                    ensure!(pair::valid_digits(&s), "请输入手机显示的 8 位数字码");
                    s
                };
                let qr = if arg == "qr" {
                    pair::qr(&pair::invitation(addr, &secret))?
                } else {
                    Default::default()
                };
                let job = pair::host(addr, secret)?;
                self.enrollment = Some(Enrollment::Waiting {
                    job,
                    addr,
                    account: Some((id, ui.get_mode())),
                    candidate: None,
                });
                ui.set_rc_qr(qr);
                ui.set_rc_addr(addr.to_string().into());
                ui.set_rc_digits("".into());
                ui.set_rc_waiting(true);
                ui.set_rc_status(
                    if arg == "qr" {
                        "请用手机应用扫码"
                    } else {
                        "请在手机上点「开始配对」"
                    }
                    .into(),
                );
            }
            "digits" if !ui.get_rc_host() => {
                let s = pair::digits()?;
                ui.set_rc_digits(s.as_str().into());
                self.enrollment = Some(Enrollment::Digits(s, deadline));
                ui.set_rc_status("请把数字码输入电脑，开启配对后再点击下方按钮".into());
            }
            "scan" if !ui.get_rc_host() && !ui.get_rc_can_host() => {
                self.enrollment = Some(Enrollment::Scan(Scanner::open()?, deadline));
                ui.set_rc_status("请扫描电脑上的配对二维码".into());
            }
            _ => bail!("配对方式无效"),
        }
        ui.set_rc_seconds(pair::LIFETIME.as_secs() as i32);
        ui.set_rc_pairing(true);
        Ok(())
    }
    pub(super) fn pump_pairing(&mut self, d: &mut Desk, ui: &MainWindow) -> Result<()> {
        let Some(p) = &mut self.enrollment else {
            return Ok(());
        };
        let remaining = match p {
            Enrollment::Scan(_, deadline) | Enrollment::Digits(_, deadline) => {
                deadline.saturating_duration_since(Instant::now()).as_secs()
            }
            Enrollment::Waiting { job, .. } => job.remaining(),
        };
        ensure!(remaining > 0 && ui.get_rc_open(), "配对已过期，请重新生成");
        ui.set_rc_seconds(remaining as i32);
        match p {
            Enrollment::Scan(scanner, deadline) => {
                let until = *deadline;
                if let Some(payload) = scanner.poll()? {
                    let (addr, secret) = pair::parse_invitation(&payload)?;
                    self.join(ui, addr, secret, until)?;
                }
            }
            Enrollment::Digits(..) => {}
            Enrollment::Waiting {
                job,
                addr,
                account,
                candidate,
            } => {
                if let Some((id, mode)) = account.as_ref() {
                    ensure!(
                        *mode == ui.get_mode() && *id == d.identity()?,
                        "账户已切换，请重新配对"
                    );
                }
                match job.rx.try_recv() {
                    Ok(pair::Progress::Confirm { device, ip }) => {
                        ui.set_rc_candidate(format!("{device}   ·   {ip}").into());
                        ui.set_rc_status("请核对手机标识，仅允许自己的设备连接".into());
                        ui.set_rc_qr(Default::default());
                        *candidate = Some((device, ip));
                    }
                    Ok(pair::Progress::Ready { link, device }) => {
                        let host = account.is_some();
                        if let Some((id, mode)) = account.as_ref() {
                            let (expected, ip) = candidate.as_ref().context("设备未确认")?;
                            ensure!(*expected == device, "设备标识已变化");
                            d.store.remote_log(
                                &device,
                                ip,
                                "-",
                                "配对通过",
                                "已加入设备白名单，仅查询和暂停",
                            )?;
                            d.store.set("remote-allowed", &device)?;
                            ui.set_rc_allowed(device.into());
                            self.account = id.clone();
                            self.mode = *mode;
                        }
                        d.store.set("remote-address", &addr.to_string())?;
                        self.clear_pairing(ui);
                        self.host = host;
                        self.link = Some(link);
                        self.limits = None;
                        self.trust = false;
                        self.history_dirty = true;
                        ui.set_rc_code("".into());
                        ui.set_rc_show_code(false);
                        ui.set_rc_active(true);
                        ui.set_rc_trust(false);
                        ui.set_rc_armed(false);
                        ui.set_rc_status("配对通过，正在安全连接…".into());
                        if host {
                            self.local_state(d, ui);
                        }
                    }
                    Ok(pair::Progress::Failed(msg)) => bail!(msg),
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => bail!("配对中断，请重新生成"),
                }
            }
        }
        Ok(())
    }
}
