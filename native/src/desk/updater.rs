use super::*;
use crate::updates::catalog::{self, Catalog};
mod content;
use crate::updates::{Event, Job, Release, VERSION};

const AUTO: &str = "automatic-update-checks";
const DOWNLOAD: &str = "automatic-update-download";
const PERIOD: Duration = Duration::from_secs(6 * 3600);
const RETRY: Duration = Duration::from_secs(15 * 60);
const VERIFIED: &str = "已通过签名和文件校验";

#[derive(Default)]
pub(super) struct Updater {
    job: Option<Job>,
    release: Option<Release>,
    ready: bool,
    check_due: Option<Instant>,
    content_job: Option<Job>,
    pub(super) content: Catalog,
    accent: String,
    topic: Option<usize>,
    selected: Option<usize>,
    locale: Option<i32>,
}

impl Updater {
    pub(super) fn verified_notes(&self) -> Option<(&str, &str)> {
        self.release
            .as_ref()
            .map(|r| (r.version.as_str(), r.notes.as_str()))
    }

    pub fn init(&mut self, ui: &MainWindow, store: &Store) {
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
        let auto = store.get::<bool>(AUTO).ok().flatten().unwrap_or(true);
        ui.set_auto_check(auto);
        ui.set_auto_download(store.get::<bool>(DOWNLOAD).ok().flatten().unwrap_or(false));
        self.check_due = auto.then(|| Instant::now() + Duration::from_secs(10));
        self.content = Catalog::load(store);
        self.accent = store
            .get::<String>("display-accent")
            .ok()
            .flatten()
            .unwrap_or_default();
        self.topic = None;
        self.locale = None;
        self.selected = None;
        self.labels(ui);
    }

    pub(super) fn labels(&mut self, ui: &MainWindow) {
        let lang = ui.get_language();
        if self.locale != Some(lang) {
            ui.set_market_presets(model(
                self.content
                    .features
                    .views
                    .iter()
                    .map(|v| SharedString::from(v.label(lang)))
                    .chain(
                        self.content
                            .collections
                            .iter()
                            .map(|g| g.name[lang.clamp(0, 3) as usize].as_str().into()),
                    )
                    .collect(),
            ));
            self.display_content(ui);
            self.locale = Some(lang);
        }
        ui.set_market_preset(self.selected.map_or(-1, |i| i as i32));
    }

    pub fn select(&mut self, ui: &MainWindow, index: i32) -> Result<()> {
        ensure!(
            index >= -1
                && index
                    < (self.content.features.views.len() + self.content.collections.len()) as i32,
            "无效的行情筛选条件"
        );
        self.selected = usize::try_from(index).ok();
        self.labels(ui);
        Ok(())
    }

    pub fn filter(&self, rows: &mut Vec<&Tick>) {
        if let Some(v) = self
            .selected
            .and_then(|i| self.content.features.views.get(i))
        {
            v.filter(rows);
        } else if let Some(group) = self
            .selected
            .and_then(|i| i.checked_sub(self.content.features.views.len()))
            .and_then(|i| self.content.collections.get(i))
        {
            rows.retain(|t| {
                t.label
                    .split_once('/')
                    .is_some_and(|(base, _)| group.symbols.iter().any(|s| s == base))
            });
        }
    }

    fn schedule(&mut self, ui: &MainWindow, now: Instant, delay: Duration) {
        self.check_due = ui.get_auto_check().then_some(now + delay);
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
    fn check(&mut self, ui: &MainWindow, store: &Store, now: Instant) {
        self.schedule(ui, now, PERIOD);
        self.content_job = Some(Job::catalog());
        ui.set_content_running(true);
        ui.set_content_failed(false);
        self.job = Some(Job::check(store.update_dir()));
        ui.set_update_downloading(false);
        self.render(ui, "正在检查更新…");
    }
    fn download(&mut self, ui: &MainWindow, store: &Store) -> Result<()> {
        let release = self.release.as_ref().context("请先检查更新")?;
        ui.set_update_percent(0);
        ui.set_update_downloading(true);
        self.ready = false;
        self.job = Some(Job::download(store.update_dir(), release.clone()));
        self.render(ui, "正在下载");
        Ok(())
    }

    pub fn pump(&mut self, ui: &MainWindow, store: &Store, allow_check: bool) -> bool {
        let now = Instant::now();
        if allow_check
            && self.job.is_none()
            && self.content_job.is_none()
            && self.check_due.is_some_and(|t| t <= now)
        {
            self.check(ui, store, now);
        }
        let dirty = self.poll_content(ui, store, now);
        ui.set_content_running(self.content_job.is_some());
        if self.locale != Some(ui.get_language()) {
            self.labels(ui);
        }
        while let Some(job) = &self.job {
            let status = match job.events.try_recv() {
                Ok(Event::Checked(v, ready)) => {
                    self.ready = ready;
                    self.release = v;
                    if ready {
                        VERIFIED
                    } else if self.release.is_some() {
                        if ui.get_auto_check()
                            && ui.get_auto_download()
                            && self.download(ui, store).is_ok()
                        {
                            return dirty;
                        }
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
                    VERIFIED
                }
                Ok(Event::Failed(msg)) => {
                    // Do not retry a large failed download without a user action.
                    if !ui.get_update_downloading() {
                        self.schedule(ui, now, RETRY);
                    }
                    self.job = None;
                    ui.set_update_downloading(false);
                    self.render(ui, &msg);
                    return dirty;
                }
                Err(mpsc::TryRecvError::Empty) => return dirty,
                _ => "更新中断，请重试",
            };
            self.job = None;
            ui.set_update_downloading(false);
            self.render(ui, status);
        }
        dirty
    }
}

impl Desk {
    pub(super) fn update_action(&mut self, ui: &MainWindow, action: &str) -> Result<()> {
        ensure!(ui.get_page() == 4, "请在设置中更新");
        let state = &mut self.updater;
        match action {
            "update-auto" => {
                let enabled = !ui.get_auto_check();
                self.store.set(AUTO, &enabled)?;
                ui.set_auto_check(enabled);
                state.schedule(ui, Instant::now(), Duration::from_secs(1));
                if enabled || state.job.is_none() && state.content_job.is_none() {
                    return Ok(());
                }
            }
            "update-auto-download" => {
                ensure!(ui.get_auto_check(), "请先开启自动检查");
                let enabled = !ui.get_auto_download();
                self.store.set(DOWNLOAD, &enabled)?;
                ui.set_auto_download(enabled);
                if enabled || !ui.get_update_downloading() {
                    return Ok(());
                }
            }
            "update-cancel" => state.schedule(ui, Instant::now(), PERIOD),
            _ => {}
        }
        if matches!(
            action,
            "update-cancel" | "update-auto" | "update-auto-download"
        ) {
            state.job = None;
            state.content_job = None;
            ui.set_content_running(false);
            ui.set_update_downloading(false);
            state.render(ui, "已取消更新");
            return Ok(());
        }
        ensure!(state.job.is_none(), "正在检查或下载更新");
        match action {
            "update-check" => state.check(ui, &self.store, Instant::now()),
            "update-download" => state.download(ui, &self.store)?,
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
            !self.personal.updating_blocked(),
            "请先完成账号配对或交易权交接"
        );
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

#[cfg(test)]
pub(super) fn exercise(desk: &mut Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::Model;
    assert!(ui.get_auto_check());
    assert!(!ui.get_auto_download());
    desk.action(ui, "update-auto", "").unwrap();
    assert!(desk.updater.check_due.is_none());
    assert!(desk.action(ui, "update-auto-download", "").is_err());
    let mut restored = Updater::default();
    restored.init(ui, &desk.store);
    assert!(!ui.get_auto_check() && restored.check_due.is_none());
    desk.action(ui, "update-auto", "").unwrap();
    desk.action(ui, "update-auto-download", "").unwrap();
    assert!(desk.updater.check_due.is_some());
    content::exercise(desk, ui, snap);
    assert_eq!(
        ui.get_market_presets().row_count(),
        desk.updater.content.features.views.len() + desk.updater.content.collections.len()
    );
    restored.init(ui, &desk.store);
    assert!(ui.get_auto_check() && ui.get_auto_download());
    assert_eq!(
        restored.content.features.revision,
        desk.updater.content.features.revision
    );
    assert_eq!(
        ui.get_market_presets().row_count(),
        desk.updater.content.features.views.len() + desk.updater.content.collections.len()
    );
    assert!(desk.updater.select(ui, 1000).is_err());
    desk.action(ui, "update-auto-download", "").unwrap();
    desk.action(ui, "page", "0").unwrap();
    if !desk.updater.content.features.views.is_empty() {
        let selected = desk.selected.clone();
        let qty = ui.get_quantity();
        let count = desk.book.sequence;
        desk.action(ui, "market-preset", "0").unwrap();
        assert_eq!(ui.get_market_preset(), 0);
        assert_eq!(desk.selected, selected);
        assert_eq!(ui.get_quantity(), qty);
        assert_eq!(desk.book.sequence, count);
        ui.set_show_sort(true);
        snap("hot-filter");
        ui.set_show_sort(false);
        desk.action(ui, "market-preset", "-1").unwrap();
    }
    desk.action(ui, "page", "4").unwrap();
    assert_eq!(ui.get_market_preset(), -1);
}
