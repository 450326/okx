//! External signers only. Wallet sessions and unsigned/signed messages stay in memory.
use anyhow::{ensure, Result};
use std::time::Instant;
pub enum Reply {
    Connected(String),
    Signed(Vec<u8>),
}
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use desktop as transport;
#[cfg(any(target_os = "android", target_os = "ios"))]
use mobile as transport;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(test, target_os = "android", target_os = "ios"))]
#[cfg_attr(test, allow(dead_code))]
mod mobile;

#[derive(Default)]
pub struct Wallet {
    transport: transport::Client,
    since: Option<Instant>,
    signing: bool,
}
impl Wallet {
    pub fn waiting(&self) -> bool {
        self.since.is_some()
    }
    pub fn start(&mut self, owner: &str, tx: &[u8]) -> Result<()> {
        ensure!(!self.waiting(), "请先完成钱包确认");
        self.signing = !tx.is_empty();
        ensure!(owner.is_empty() != self.signing, "请重新连接钱包");
        self.transport.begin(owner, tx)?;
        self.since = Some(Instant::now());
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Result<Reply>> {
        if self.since?.elapsed().as_secs() > 100 {
            self.cancel();
            return Some(Err(anyhow::anyhow!("钱包未响应，请检查钱包安装与授权")));
        }
        let r = self.transport.poll(self.signing)?;
        self.cancel();
        Some(r.and_then(|v| {
            if let Reply::Connected(owner) = &v {
                super::key(owner)?;
            }
            Ok(v)
        }))
    }
    pub fn cancel(&mut self) {
        self.since = None;
        self.transport.cancel();
    }
}
