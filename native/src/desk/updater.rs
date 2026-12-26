use super::*;
use crate::updates::{Event, Job, Release, VERSION};

#[derive(Default)]
pub(super) struct Updater {
    job: Option<Job>,
    release: Option<Release>,
    ready: bool,
}
impl Updater {
    pub fn init(ui: &MainWindow) {
        ui.set_app_version(VERSION.into());
        ui.set_update_button(
            if cfg!(target_os = "ios") {
                "分享 IPA 自签"
            } else if cfg!(target_os = "android") {
                "安装更新"
            } else {
                "安装并重启"
            }
            .into(),
        );
    }
    fn render(&self, ui: &MainWindow, status: &str) {
        ui.set_update_status(status.into());
        ui.set_update_running(self.job.is_some());
        ui.set_update_ready(self.ready);
        if let Some(v) = self.release.as_ref() {
            ui.set_update_version(
                format!("{}  ·  {:.1} MB", v.version, v.size() as f64 / 1e6).into(),
            );
            ui.set_update_notes(v.notes.clone().into());
        } else {
            ui.set_update_version("".into());
            ui.set_update_notes("".into());
        }
    }
    pub fn pump(&mut self, ui: &MainWindow) {
        while let Some(job) = &self.job {
            let status = match job.events.try_recv() {
                Ok(Event::Checked(v)) => {
                    self.release = v;
                    if self.release.is_some() {
                        "发现新版本"
                    } else {
                        "已是最新版本"
                    }
                }
                Ok(Event::Progress(percent)) => {
                    ui.set_update_percent(percent);
                    continue;
                }
                Ok(Event::Downloaded) => {
                    self.ready = true;
                    "已通过签名和文件校验"
                }
                Ok(Event::Failed(msg)) => {
                    self.job = None;
                    self.render(ui, &msg);
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => "更新中断，请重试",
            };
            self.job = None;
            self.render(ui, status);
        }
    }
}

impl Desk {
    pub(super) fn update_action(&mut self, ui: &MainWindow, action: &str) -> Result<()> {
        ensure!(ui.get_page() == 4, "请在设置中更新");
        let state = &mut self.updater;
        if action == "update-cancel" {
            state.job = None;
            state.render(ui, "已取消更新");
            return Ok(());
        }
        ensure!(state.job.is_none(), "正在检查或下载更新");
        match action {
            "update-check" => {
                state.release = None;
                state.ready = false;
                state.job = Some(Job::check());
                state.render(ui, "正在检查更新…");
            }
            "update-download" => {
                let release = state.release.as_ref().context("请先检查更新")?;
                ui.set_update_percent(0);
                state.ready = false;
                state.job = Some(Job::download(self.store.update_dir(), release.clone()));
                state.render(ui, "正在下载");
            }
            "update-apply" => {
                ensure!(state.ready && state.release.is_some(), "请先下载更新");
                self.can_update(ui)?;
                ui.set_dialog(ui.get_update_button());
                ui.set_details(if cfg!(target_os="ios") {
                    "将打开分享面板。保存 IPA 后，请使用原自签工具重新签名安装。"
                }else {
                    "更新前将自动备份本地模拟数据。应用重启期间本地挂单与风控会暂停，交易所订单不会撤销。"
                }.into());
                self.prompt = Some(Prompt::InstallUpdate);
            }
            _ => bail!("未知操作"),
        }
        Ok(())
    }
    fn can_update(&self, ui: &MainWindow) -> Result<()> {
        ensure!(
            !self.busy
                && !self.ai_active()
                && !self.remote.updating_blocked()
                && !ui.get_rc_active(),
            "请先结束交易操作、暂停自动策略并断开远程控制"
        );
        Ok(())
    }
    pub(super) fn install_update(&mut self, ui: &MainWindow) -> Result<()> {
        self.can_update(ui)?;
        let state = &mut self.updater;
        ensure!(state.ready && state.job.is_none(), "请先下载更新");
        let release = state.release.as_ref().context("请先检查更新")?;
        self.store
            .snapshot(true)
            .context("更新前备份失败，已停止安装")?;
        ui.set_backup(self.store.backup_note.clone().into());
        match release.install(&self.store.update_dir()) {
            Ok(msg) => state.render(ui, msg),
            Err(e) => {
                if e.to_string() == crate::updates::CORRUPT {
                    state.ready = false;
                }
                state.render(ui, &e.to_string());
            }
        }
        Ok(())
    }
}
