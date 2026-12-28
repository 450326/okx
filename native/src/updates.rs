//! A signed release index is fetched only from the official repo. No login or trading
//! data enters this client. A verified version and a fixed platform suffix determine
//! the only file it can download.
pub(crate) mod catalog;
pub(crate) mod features;
mod install;
#[cfg(test)]
mod tests;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ring::signature::{UnparsedPublicKey, ED25519};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    time::Duration,
};
use url::Url;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const PUBLIC_KEY: &str = include_str!("../update-key.txt");
const INDEX: &str = "https://raw.githubusercontent.com/450326/okx/main/updates/agent.json";
const API: &str = "https://api.github.com/repos/450326/okx/contents/updates/agent.json?ref=main";
const BAD: &str = "更新信息无效，请稍后重试";
const NETWORK: &str = "无法连接更新服务，请检查网络后重试";
pub(crate) const CORRUPT: &str = "安装包校验失败，请重新下载";
const DISK: &str = "无法保存更新，请检查存储空间与权限";
const MAX_SIZE: u64 = 160 * 1024 * 1024;
const MAX_INDEX: u64 = 32 * 1024;

fn platform() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("windows-x64-setup.exe"),
        ("linux", "x86_64") => Ok("linux-x64.tar.xz"),
        ("android", "aarch64") => Ok("arm64-v8a.apk"),
        ("android", "arm") => Ok("armeabi-v7a.apk"),
        ("ios", "aarch64") => Ok("iOS-unsigned.ipa"),
        _ => bail!("暂时没有适合此设备的安装包"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    version: String,
    notes: String,
    files: Vec<Asset>,
}
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct Asset {
    name: String,
    size: u64,
    sha256: String,
}
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    file: Asset,
}
impl Release {
    pub fn size(&self) -> u64 {
        self.file.size
    }
    fn url(&self) -> String {
        format!(
            "https://github.com/450326/okx/releases/download/v{}/{}",
            self.version, self.file.name
        )
    }
    fn path(&self, dir: &Path) -> PathBuf {
        dir.join(&self.file.name)
    }
    fn verify_file(&self, dir: &Path) -> Result<File> {
        let path = self.path(dir);
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1);
        }
        let mut file = options.open(&path).context(CORRUPT)?;
        ensure!(file.metadata()?.len() == self.size(), CORRUPT);
        let mut digest = Sha256::new();
        std::io::copy(&mut file, &mut digest).context(CORRUPT)?;
        ensure!(
            format!("{:x}", digest.finalize()) == self.file.sha256,
            CORRUPT
        );
        Ok(file)
    }
    pub fn install(&self, dir: &Path) -> Result<&'static str> {
        let _verified = self.verify_file(dir)?;
        install::apply(&self.path(dir))
    }
}

/// Runs after the window closed, the store dropped and the instance lock released.
pub(crate) fn relaunch_after_exit() {
    #[cfg(target_os = "linux")]
    install::relaunch_after_exit();
}

fn verified(data: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() as u64 <= MAX_INDEX, BAD);
    let wrap: Envelope = serde_json::from_slice(data).context(BAD)?;
    let raw = B64.decode(wrap.payload).context(BAD)?;
    let sig = B64.decode(wrap.signature).context(BAD)?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(&raw, &sig)
        .map_err(|_| anyhow::anyhow!("更新签名不匹配，已停止更新"))?;
    Ok(raw)
}

fn signed_index(data: &[u8], key: &[u8]) -> Result<Index> {
    let index: Index = serde_json::from_slice(&verified(data, key)?).context(BAD)?;
    let remote = Version::parse(&index.version).context(BAD)?;
    ensure!(
        remote.build.is_empty()
            && remote.major >= 2
            && index.version.len() <= 48
            && index.notes.chars().count() <= 220
            && !index.notes.chars().any(char::is_control),
        BAD
    );
    Ok(index)
}

// Read-only fallback for the home feed. The published notes do not confer
// permission to install anything or change the updater's version checks.
pub(crate) fn published_notes() -> Result<(String, String)> {
    let key = B64.decode(PUBLIC_KEY.trim()).context(BAD)?;
    let index = signed_index(include_bytes!("../../updates/agent.json"), &key)?;
    Ok((index.version, index.notes))
}

fn inspect(data: &[u8], key: &[u8], installed: &str, suffix: &str) -> Result<Option<Release>> {
    let index = signed_index(data, key)?;
    let remote = Version::parse(&index.version).context(BAD)?;
    let local = Version::parse(installed).context(BAD)?;
    if remote <= local || (local.pre.is_empty() && !remote.pre.is_empty()) {
        return Ok(None);
    }
    // The first index was bootstrapped from the already published QuickPair assets.
    let name = if index.version == "2.0.0-alpha.6.1" {
        format!("OKX-QuickPair-{suffix}")
    } else if remote < Version::new(2, 1, 0) {
        format!("OKX-Native-{}-{suffix}", index.version)
    } else {
        format!("OKX-AI-Agent-{}-{suffix}", index.version)
    };
    let mut matches = index.files.into_iter().filter(|a| a.name == name);
    let file = matches.next().context("暂时没有适合此设备的安装包")?;
    ensure!(
        matches.next().is_none()
            && (1..=MAX_SIZE).contains(&file.size)
            && file.sha256.len() == 64
            && file
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        BAD
    );
    Ok(Some(Release {
        version: index.version,
        notes: index.notes,
        file,
    }))
}

// Follow only GitHub's own HTTPS asset redirects. Never use a URL from metadata.
fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "raw.githubusercontent.com"
                    | "api.github.com"
                    | "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}
fn request(address: &str, limit: u64) -> Result<ureq::Response> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .timeout(Duration::from_secs(if limit == MAX_INDEX {
            18
        } else {
            240
        }))
        .build();
    let mut url = Url::parse(address).context(BAD)?;
    for _ in 0..5 {
        ensure!(allowed(&url), BAD);
        let r = agent
            .get(url.as_str())
            .set(
                "User-Agent",
                concat!("OKX-AI-Agent/", env!("CARGO_PKG_VERSION")),
            )
            .set(
                "Accept",
                "application/vnd.github.raw+json, application/octet-stream",
            )
            .set("Accept-Encoding", "identity")
            .call()
            .map_err(|_| anyhow::anyhow!(NETWORK))?;
        match r.status() {
            200 => {
                if let Some(len) = r.header("Content-Length") {
                    ensure!(len.parse::<u64>().context(BAD)? <= limit, BAD);
                }
                return Ok(r);
            }
            301 | 302 | 303 | 307 | 308 => {
                url = url.join(r.header("Location").context(BAD)?).context(BAD)?
            }
            _ => bail!(NETWORK),
        }
    }
    bail!(NETWORK)
}
fn fetch_index(addresses: [&str; 2], cancel: &AtomicBool) -> Result<Vec<u8>> {
    let mut last = anyhow::anyhow!(NETWORK);
    for address in addresses {
        if cancel.load(Ordering::Relaxed) {
            bail!("已取消更新")
        }
        let mut bytes = Vec::new();
        match request(address, MAX_INDEX).and_then(|r| {
            r.into_reader()
                .take(MAX_INDEX + 1)
                .read_to_end(&mut bytes)
                .context(NETWORK)
        }) {
            Ok(_) => return Ok(bytes),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn save(
    mut reader: impl Read,
    dir: &Path,
    release: &Release,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    fs::create_dir_all(dir).context(DISK)?;
    let path = release.path(dir);
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = dir.join(format!(
        ".{}.{}.{}.partial",
        release.file.name,
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .context(DISK)?;
    let result = (|| -> Result<()> {
        let mut sum = Sha256::new();
        let mut total = 0;
        let mut percent = 0;
        let mut buf = [0u8; 64 * 1024];
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消更新");
            let n = reader.read(&mut buf).context(NETWORK)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(total <= release.size(), CORRUPT);
            output.write_all(&buf[..n]).context(DISK)?;
            sum.update(&buf[..n]);
            let next = 100 * total / release.size();
            if next > percent {
                progress(next);
                percent = next;
            }
        }
        ensure!(
            total == release.size() && format!("{:x}", sum.finalize()) == release.file.sha256,
            CORRUPT
        );
        output.sync_all().context(DISK)?;
        drop(output);
        ensure!(!cancel.load(Ordering::Relaxed), "已取消更新");
        if path.exists() {
            fs::remove_file(&path).context(DISK)?
        }
        fs::rename(&tmp, &path).context(DISK)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub enum Event {
    Checked(Option<Release>, bool),
    Catalog(Box<catalog::Catalog>, String),
    Progress(i32),
    Downloaded,
    Failed(String),
}
pub struct Job {
    pub events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Job {
    fn spawn(
        run: impl FnOnce(&AtomicBool, &Sender<Event>) -> Result<Event> + Send + 'static,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, events) = mpsc::channel();
        std::thread::spawn(move || {
            let end = run(&flag, &tx).unwrap_or_else(|e| Event::Failed(e.to_string()));
            let _ = tx.send(end);
        });
        Self { events, cancel }
    }
    pub fn check(dir: PathBuf) -> Self {
        Self::spawn(move |cancel, _| {
            let data = fetch_index([INDEX, API], cancel)?;
            let key = B64.decode(PUBLIC_KEY.trim()).context(BAD)?;
            let release = inspect(&data, &key, VERSION, platform()?)?;
            let ready = release
                .as_ref()
                .is_some_and(|v| v.verify_file(&dir).is_ok());
            Ok(Event::Checked(release, ready))
        })
    }
    pub fn download(dir: PathBuf, release: Release) -> Self {
        Self::spawn(move |cancel, tx| {
            let r = request(&release.url(), release.size())?;
            save(r.into_reader(), &dir, &release, cancel, |n| {
                let _ = tx.send(Event::Progress(n as i32));
            })?;
            Ok(Event::Downloaded)
        })
    }
}
