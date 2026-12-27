//! One short-lived, loopback-only Wallet Standard request. No local RPC or command interface.
use super::Reply;
use anyhow::{bail, ensure, Context, Result};
use base64::{
    engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD},
    Engine,
};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Client {
    result: Option<Receiver<String>>,
    stop: Option<mpsc::Sender<()>>,
}
impl Client {
    pub fn begin(&mut self, owner: &str, tx: &[u8]) -> Result<()> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).context("无法启动本机钱包连接")?;
        let host = listener.local_addr()?.to_string();
        listener.set_nonblocking(true)?;
        let mut random = [0u8; 32];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| anyhow::anyhow!("无法创建钱包请求"))?;
        let token = URL_SAFE_NO_PAD.encode(random);
        let url = format!("http://{host}/{token}");
        let page = include_str!("sign.html")
            .replace("@OWNER@", owner)
            .replace("@TX@", &B64.encode(tx))
            .replace("@NONCE@", &token);
        let (sender, receiver) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        std::thread::spawn(move || {
            let at = Instant::now();
            while at.elapsed() < Duration::from_secs(105)
                && matches!(stopped.try_recv(), Err(TryRecvError::Empty))
            {
                match listener.accept() {
                    Ok((stream, peer)) if peer.ip().is_loopback() => {
                        if let Ok(Some(value)) = serve(stream, &host, &token, &page) {
                            let _ = sender.send(value);
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(40))
                    }
                    _ => break,
                }
            }
        });
        crate::news::platform::open(&url)?;
        self.stop = Some(stop);
        self.result = Some(receiver);
        Ok(())
    }
    pub fn cancel(&mut self) {
        self.stop = None;
        self.result = None;
    }
    pub fn poll(&self, signing: bool) -> Option<Result<Reply>> {
        match self.result.as_ref()?.try_recv() {
            Ok(s) if s == "cancel" => Some(Err(anyhow::anyhow!("钱包已取消"))),
            Ok(s) if signing => Some(B64.decode(s).context("钱包响应无效").map(Reply::Signed)),
            Ok(s) => Some(Ok(Reply::Connected(s))),
            Err(TryRecvError::Empty) => None,
            Err(_) => Some(Err(anyhow::anyhow!("本机钱包连接已关闭"))),
        }
    }
}
fn serve(mut socket: TcpStream, host: &str, token: &str, page: &str) -> Result<Option<String>> {
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut buf = [0; 8192];
    let mut len = 0;
    let start = Instant::now();
    let end = loop {
        ensure!(start.elapsed().as_secs() < 3);
        let n = socket.read(&mut buf[len..])?;
        ensure!(n > 0);
        len += n;
        if let Some(i) = buf[..len].windows(4).position(|s| s == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let mut lines = std::str::from_utf8(&buf[..end])?.lines();
    let path = lines.next().context("缺少请求")?;
    let header = |name: &str| {
        let mut items = lines
            .clone()
            .filter_map(|s| s.split_once(':'))
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim());
        let first = items.next();
        if items.next().is_some() {
            None
        } else {
            first
        }
    };
    ensure!(header("host") == Some(host) && header("Transfer-Encoding").is_none());
    let (value, body) = if path == format!("GET /{token} HTTP/1.1") {
        (None, page)
    } else if path == format!("POST /{token} HTTP/1.1") {
        ensure!(
            header("origin") == Some(format!("http://{host}").as_str())
                && header("X-Wallet-Reply") == Some("1")
        );
        let n: usize = header("content-length").context("缺少内容")?.parse()?;
        ensure!((1..=1800).contains(&n) && end + n <= buf.len() && len <= end + n);
        socket.read_exact(&mut buf[len..end + n])?;
        (
            Some(std::str::from_utf8(&buf[end..end + n])?.to_owned()),
            "OK",
        )
    } else {
        bail!("未知请求")
    };
    write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; script-src 'nonce-{token}'; style-src 'nonce-{token}'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n{body}",body.len())?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_accepts_only_this_origin_and_one_time_path() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        for (path, origin, allowed) in [
            ("wrong", host.as_str(), false),
            ("one", "example.com", false),
            ("one", host.as_str(), true),
        ] {
            let mut c = TcpStream::connect(&host).unwrap();
            let stream = listener.accept().unwrap().0;
            write!(c,"POST /{path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{origin}\r\nX-Wallet-Reply: 1\r\nContent-Length: 6\r\n\r\ncancel").unwrap();
            let reply = serve(stream, &host, "one", "test");
            assert_eq!(reply.ok().flatten().as_deref(), allowed.then_some("cancel"));
        }
    }
}
