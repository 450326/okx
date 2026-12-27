//! WSS over one private interface. TLS 1.3 raw public keys (RFC 7250), pinned on pairing.
//! A new TLS exporter binds the authenticated HTTP upgrade and every frame to this connection.
use super::Wire;
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
    signature::Ed25519KeyPair,
};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{ring as provider, verify_tls13_signature_with_raw_key},
    pki_types::{
        CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime,
    },
    server::AlwaysResolvesServerRawPublicKeys,
    sign::CertifiedKey,
    ClientConfig, ClientConnection, DigitallySignedStruct, ServerConfig, ServerConnection,
    SignatureScheme, StreamOwned,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tungstenite::{
    client::{client_with_config, IntoClientRequest},
    handshake::server::{ErrorResponse, Request, Response},
    protocol::WebSocketConfig,
    Message, WebSocket,
};
use zeroize::Zeroizing;

use crate::book::now;
pub mod pair;
const PATH: &str = "/control";
const LABEL: &[u8] = b"EXPORTER-OKX-remote-v1";
const TTL: u64 = 20;
type Secret = Zeroizing<[u8; 16]>;
pub type Flag = Arc<AtomicBool>;
type Out = SyncSender<Wire>;
pub fn token() -> Result<String> {
    Ok(B64.encode(random::<16>()?))
}
pub fn device() -> Result<String> {
    Ok(B64.encode(random::<9>()?))
}
pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut data = [0; N];
    SystemRandom::new()
        .fill(&mut data)
        .map_err(|_| anyhow!("无法生成配对随机数"))?;
    Ok(data)
}
fn private(ip: Ipv4Addr) -> bool {
    ip.is_private()
        || ip.is_loopback()
        || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
}
/// Only suggest interfaces the private WSS transport itself accepts.
pub(crate) fn local_addresses(port: u16) -> Vec<SocketAddrV4> {
    let mut choices = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|interface| match interface.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_loopback() && private(ip) => {
                Some(SocketAddrV4::new(ip, port))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    choices.sort_by_key(|a| (a.ip().is_private(), *a.ip()));
    choices.dedup();
    choices
}

pub fn address(s: &str) -> Result<SocketAddrV4> {
    let addr = s
        .trim()
        .strip_prefix("wss://")
        .unwrap_or(s.trim())
        .parse::<SocketAddrV4>()
        .context("请填写私网 IPv4:端口，仅允许 WSS")?;
    ensure!(
        private(*addr.ip()) && addr.port() >= 1024,
        "只允许局域网、Tailscale 或本机地址，端口 1024–65535"
    );
    Ok(addr)
}
fn valid_id(s: &str) -> bool {
    s.len() == 12
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
#[derive(Debug)]
enum Pin {
    Control([u8; 32]),
    // Only used by /pair. Authenticate this ephemeral TLS session with SPAKE2
    // and mutual exporter-bound confirmation before exchanging any credentials.
    PairingOnly,
}
impl ServerCertVerifier for Pin {
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if !chain.is_empty()
            || match self {
                Self::Control(pin) => Sha256::digest(leaf.as_ref())[..] != *pin,
                Self::PairingOnly => {
                    leaf.as_ref().len() != 44
                        || !leaf.as_ref().starts_with(&[
                            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
                        ])
                }
            }
        {
            return Err(rustls::Error::General("主机公钥不匹配".into()));
        }
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("只允许 TLS 1.3".into()))
    }
    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        leaf: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature_with_raw_key(
            msg,
            &SubjectPublicKeyInfoDer::from(leaf.as_ref()),
            sig,
            &tls_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}
// This project already uses the ring provider on Android, iOS and desktop.
#[allow(deprecated)]
fn tls_provider() -> rustls::crypto::CryptoProvider {
    provider::default_provider()
}
pub(crate) fn generate_identity() -> Result<Vec<u8>> {
    Ok(Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| anyhow!("TLS 密钥生成失败"))?
        .as_ref()
        .to_vec())
}
fn tls_host() -> Result<(ServerConfig, [u8; 32])> {
    tls_identity(&Zeroizing::new(generate_identity()?))
}
fn tls_identity(pk: &[u8]) -> Result<(ServerConfig, [u8; 32])> {
    let key = provider::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(pk))?;
    let public = key
        .public_key()
        .context("无法创建 TLS 公钥")?
        .as_ref()
        .to_vec();
    let pin = Sha256::digest(&public).into();
    let identity = CertifiedKey::new(vec![CertificateDer::from(public)], key);
    let cfg = ServerConfig::builder_with_provider(Arc::new(tls_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(
            identity,
        ))));
    Ok((cfg, pin))
}
const SYNC_LIMIT: usize = 12 * 1024 * 1024;
fn config(sync: bool) -> Option<WebSocketConfig> {
    let max = if sync { SYNC_LIMIT } else { 32768 };
    Some(
        WebSocketConfig::default()
            .max_message_size(Some(max))
            .max_frame_size(Some(max))
            .read_buffer_size(4096)
            .write_buffer_size(0),
    )
}
struct Auth {
    device: String,
    key: Secret,
}
impl Auth {
    fn proof(&self, binding: &[u8; 32]) -> hmac::Tag {
        let mut h = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, &*self.key));
        h.update(b"upgrade-v1");
        h.update(binding);
        h.update(self.device.as_bytes());
        h.sign()
    }
    fn approve(&self, req: &Request, binding: &[u8; 32]) -> bool {
        let h = req.headers();
        let Some(mac) = h
            .get("x-okx-proof")
            .and_then(|v| B64.decode(v.as_bytes()).ok())
        else {
            return false;
        };
        let mut bytes = b"upgrade-v1".to_vec();
        bytes.extend(binding);
        bytes.extend(self.device.as_bytes());
        req.uri()
            .path_and_query()
            .is_some_and(|p| p.as_str() == PATH)
            && !h.contains_key("origin")
            && h.get("x-okx-device")
                .is_some_and(|v| v.as_bytes() == self.device.as_bytes())
            && hmac::verify(&hmac::Key::new(hmac::HMAC_SHA256, &*self.key), &bytes, &mac).is_ok()
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    seq: u64,
    at: i64,
    nonce: String,
    body: String,
    mac: String,
}
struct Channel {
    key: hmac::Key,
    endpoint: &'static str,
    seq: u64,
}
impl Channel {
    fn new(auth: &Auth, binding: &[u8; 32], endpoint: &'static str) -> Self {
        let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &*auth.key), binding);
        Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, tag.as_ref()),
            endpoint,
            seq: 0,
        }
    }
    fn canonical(&self, p: &Packet) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            self.endpoint,
            p.seq,
            p.at,
            &p.nonce,
            &p.body,
        ))?)
    }
    fn pack(&mut self, wire: &Wire) -> Result<Message> {
        self.seq += 1;
        let mut p = Packet {
            seq: self.seq,
            at: now(),
            nonce: token()?,
            body: serde_json::to_string(wire)?,
            mac: String::new(),
        };
        p.mac = B64.encode(hmac::sign(&self.key, &self.canonical(&p)?).as_ref());
        let raw = serde_json::to_string(&p)?;
        ensure!(
            raw.len()
                <= if matches!(wire, Wire::Ledger(_)) {
                    SYNC_LIMIT
                } else {
                    32768
                },
            "消息过长"
        );
        Ok(Message::text(raw))
    }
    fn unpack(&mut self, raw: &str, clock: i64) -> Result<Wire> {
        let p: Packet = serde_json::from_str(raw).context("协议格式无效")?;
        let mac = B64.decode(&p.mac).context("签名格式无效")?;
        hmac::verify(&self.key, &self.canonical(&p)?, &mac).map_err(|_| anyhow!("指令签名错误"))?;
        ensure!(
            p.at.abs_diff(clock) <= TTL && p.seq == self.seq + 1 && p.nonce.len() == 22,
            "一次性令牌过期或重复，请同步时钟"
        );
        self.seq = p.seq;
        serde_json::from_str(&p.body).context("不支持的指令格式")
    }
}

#[derive(Clone)]
pub struct Peer {
    pub ip: String,
    pub device: String,
    pub closed: Flag,
    pub stop: Flag,
    tx: Out,
}
impl Peer {
    pub fn live(&self) -> bool {
        !self.closed.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire)
    }
    pub fn send(&self, m: Wire) -> Result<()> {
        ensure!(self.live(), "远程连接已断开");
        self.tx
            .try_send(m)
            .map_err(|_| anyhow!("队列已满或连接已断开"))
    }
    pub fn same(&self, p: &Peer) -> bool {
        Arc::ptr_eq(&self.closed, &p.closed)
    }
}
pub enum Event {
    Up(Peer),
    Down(String),
    Rejected(String, String, String),
    Data(Wire, Instant),
    Emergency(String, String, String),
}
pub struct Link {
    pub rx: Receiver<Event>,
    stop: Flag,
    socket: Arc<Mutex<Option<TcpStream>>>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut s) = self.socket.lock() {
            if let Some(sock) = s.take() {
                let _ = sock.shutdown(Shutdown::Both);
            }
        }
    }
}
struct Runtime {
    sync: bool,
    auth: Auth,
    stop: Flag,
    socket: Arc<Mutex<Option<TcpStream>>>,
    events: SyncSender<Event>,
}
fn setup(auth: Auth, sync: bool) -> (Link, Runtime) {
    let (events, rx) = sync_channel(if sync { 4 } else { 96 });
    let stop = Arc::new(AtomicBool::new(false));
    let socket = Arc::new(Mutex::new(None));
    (
        Link {
            rx,
            stop: stop.clone(),
            socket: socket.clone(),
        },
        Runtime {
            sync,
            auth,
            stop,
            socket,
            events,
        },
    )
}
#[derive(Default)]
struct Limits {
    ips: HashMap<Ipv4Addr, (Instant, u32, u32)>,
}
impl Limits {
    fn allow(&mut self, ip: Ipv4Addr, request: bool) -> bool {
        self.ips.retain(|_, (t, _, _)| t.elapsed().as_secs() < 60);
        if self.ips.len() >= 256 && !self.ips.contains_key(&ip) {
            return false;
        }
        let (start, connect, commands) =
            self.ips.entry(ip).or_insert_with(|| (Instant::now(), 0, 0));
        if *connect > 8 || *commands > 24 {
            return false;
        }
        if request {
            *commands += 1
        } else {
            *connect += 1
        }
        if *connect > 8 || *commands > 24 {
            *start = Instant::now();
            return false;
        }
        true
    }
}
impl Runtime {
    fn prep(&self, tcp: &TcpStream) -> Result<()> {
        // Accepted sockets inherit nonblocking mode on Windows. Use bounded blocking I/O.
        tcp.set_nonblocking(false)?;
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(Duration::from_secs(4)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(4)))?;
        *self.socket.lock().map_err(|_| anyhow!("连接已关闭"))? = Some(tcp.try_clone()?);
        ensure!(!self.stop.load(Ordering::Acquire), "远程已关闭");
        Ok(())
    }
    fn serve(
        &self,
        mut tcp: TcpStream,
        ip: Ipv4Addr,
        cfg: Arc<ServerConfig>,
        limits: &mut Limits,
    ) -> Result<()> {
        self.prep(&tcp)?;
        let mut tls = ServerConnection::new(cfg)?;
        let started = Instant::now();
        while tls.is_handshaking() {
            ensure!(started.elapsed().as_secs() < 6, "TLS 握手超时");
            tls.complete_io(&mut tcp).context("TLS 连接失败")?;
        }
        let bind = tls.export_keying_material([0u8; 32], LABEL, None)?;
        let stream = StreamOwned::new(tls, tcp);
        let offered = std::cell::RefCell::new(String::new());
        #[allow(clippy::result_large_err)]
        let callback =
            |r: &Request, res: Response| -> std::result::Result<Response, ErrorResponse> {
                if let Some(id) = r
                    .headers()
                    .get("x-okx-device")
                    .and_then(|v| v.to_str().ok())
                    .filter(|s| valid_id(s))
                {
                    *offered.borrow_mut() = id.into()
                }
                if self.auth.approve(r, &bind) {
                    Ok(res)
                } else {
                    let mut err = ErrorResponse::new(None);
                    *err.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                    Err(err)
                }
            };
        let ws = tungstenite::accept_hdr_with_config(stream, callback, config(self.sync)).map_err(
            |_reason| {
                let _ = self.events.try_send(Event::Rejected(
                    ip.to_string(),
                    offered.borrow().clone(),
                    "设备不在白名单或密钥错误".into(),
                ));
                anyhow!("设备鉴权失败")
            },
        )?;
        ws.get_ref()
            .sock
            .set_read_timeout(Some(Duration::from_millis(120)))?;
        self.run(ws, ip, bind, Some(limits))
    }
    fn dial(&self, addr: SocketAddrV4, pin: [u8; 32]) -> Result<()> {
        let mut tcp = TcpStream::connect_timeout(&SocketAddr::V4(addr), Duration::from_secs(5))
            .context("主机不可达，请检查私网和端口")?;
        self.prep(&tcp)?;
        let cfg = ClientConfig::builder_with_provider(Arc::new(tls_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pin::Control(pin)))
            .with_no_client_auth();
        let mut tls = ClientConnection::new(
            Arc::new(cfg),
            ServerName::from(std::net::IpAddr::V4(*addr.ip())),
        )?;
        let started = Instant::now();
        while tls.is_handshaking() {
            ensure!(started.elapsed().as_secs() < 6, "TLS 握手超时");
            tls.complete_io(&mut tcp)
                .context("主机公钥不匹配或 TLS 连接失败，请核对配对码")?;
        }
        let bind = tls.export_keying_material([0u8; 32], LABEL, None)?;
        let mut request = format!("wss://{addr}{PATH}").into_client_request()?;
        request
            .headers_mut()
            .insert("x-okx-device", self.auth.device.parse()?);
        request.headers_mut().insert(
            "x-okx-proof",
            B64.encode(self.auth.proof(&bind).as_ref()).parse()?,
        );
        let (ws, _) = client_with_config(request, StreamOwned::new(tls, tcp), config(self.sync))
            .map_err(|_reason| anyhow!("设备未授权、密钥错误或主机处于冷却期"))?;
        ws.get_ref()
            .sock
            .set_read_timeout(Some(Duration::from_millis(120)))?;
        self.run(ws, *addr.ip(), bind, None)
    }

    fn run<S: Read + Write>(
        &self,
        mut ws: WebSocket<S>,
        ip: Ipv4Addr,
        bind: [u8; 32],
        mut limits: Option<&mut Limits>,
    ) -> Result<()> {
        let host = limits.is_some();
        let (tx, rx) = sync_channel(if self.sync { 4 } else { 64 });
        let closed = Arc::new(AtomicBool::new(false));
        struct End(Flag);
        impl Drop for End {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let _end = End(closed.clone());
        let peer = Peer {
            ip: ip.to_string(),
            device: self.auth.device.clone(),
            closed: closed.clone(),
            stop: self.stop.clone(),
            tx,
        };
        self.events
            .try_send(Event::Up(peer))
            .map_err(|_| anyhow!("事件队列繁忙"))?;
        let (a, b) = if host {
            ("host", "phone")
        } else {
            ("phone", "host")
        };
        let mut send = Channel::new(&self.auth, &bind, a);
        let mut recv = Channel::new(&self.auth, &bind, b);
        let mut seen = Instant::now();
        let mut ping = Instant::now();
        while !self.stop.load(Ordering::Acquire) && !closed.load(Ordering::Acquire) {
            ensure!(seen.elapsed().as_secs() < 25, "心跳超时，连接已断开");
            if ping.elapsed().as_secs() >= 8 {
                ws.send(send.pack(&Wire::Heartbeat)?)?;
                ping = Instant::now()
            }
            for wire in rx.try_iter().take(12) {
                ws.send(send.pack(&wire)?)?
            }
            match ws.read() {
                Ok(Message::Text(text)) => {
                    let wire = match recv.unpack(text.as_str(), now()) {
                        Ok(w) => w,
                        Err(e) => {
                            if host {
                                let _ = ws.send(send.pack(&Wire::Receipt {
                                    id: "-".into(),
                                    stage: "执行失败".into(),
                                    detail: e.to_string(),
                                    confirm: None,
                                })?);
                            }
                            return Err(e);
                        }
                    };
                    if self.sync {
                        ensure!(
                            matches!(wire, Wire::Heartbeat | Wire::Ledger(_)),
                            "账号通道不接收交易指令"
                        );
                        if !matches!(wire, Wire::Heartbeat) {
                            if let Some(l) = limits.as_mut() {
                                ensure!(l.allow(ip, true), "同步请求过于频繁");
                            }
                        }
                    } else if let Some(l) = limits.as_mut() {
                        ensure!(
                            matches!(wire, Wire::Request { .. } | Wire::Heartbeat),
                            "不支持的指令"
                        );
                        // A signed emergency stop never queues behind a model or order.
                        if let Wire::Request {
                            id,
                            command: super::Command::Emergency,
                        } = &wire
                        {
                            ensure!(
                                id.len() == 22
                                    && id.bytes().all(|c| c.is_ascii_alphanumeric()
                                        || c == b'-'
                                        || c == b'_'),
                                "请求编号错误"
                            );
                            self.stop.store(true, Ordering::Release);
                            let _ = self.events.try_send(Event::Emergency(
                                ip.to_string(),
                                self.auth.device.clone(),
                                id.clone(),
                            ));
                            let _ = ws.send(send.pack(&Wire::Receipt {
                                id: id.clone(),
                                stage: "紧急切断".into(),
                                detail: "主机已停止远程服务，已发送的委托不会撤销".into(),
                                confirm: None,
                            })?);
                            return Ok(());
                        }
                        if !matches!(wire, Wire::Heartbeat) && !l.allow(ip, true) {
                            let id = if let Wire::Request { id, .. } = wire {
                                id
                            } else {
                                String::new()
                            };
                            let _ = ws.send(send.pack(&Wire::Receipt {
                                id,
                                stage: "执行失败".into(),
                                detail: "指令过于频繁，冷却 60 秒".into(),
                                confirm: None,
                            })?);
                            bail!("指令过于频繁，冷却 60 秒")
                        }
                    } else {
                        ensure!(
                            !matches!(wire, Wire::Request { .. } | Wire::Ledger(_)),
                            "手机不接收委托请求"
                        )
                    }
                    seen = Instant::now();
                    if !matches!(wire, Wire::Heartbeat) {
                        self.events
                            .try_send(Event::Data(wire, seen))
                            .map_err(|_| anyhow!("指令队列已满，已断开"))?;
                    }
                }
                Ok(Message::Ping(_) | Message::Pong(_)) => ws.flush()?,
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                _ => bail!("网络已断开，请核对历史记录，未自动重发"),
            }
        }
        Ok(())
    }
    fn clear(&self) {
        if let Ok(mut g) = self.socket.lock() {
            if let Some(s) = g.take() {
                let _ = s.shutdown(Shutdown::Both);
            }
        }
    }
}
pub fn listen(addr: SocketAddrV4, device: &str) -> Result<(Link, String)> {
    ensure!(
        private(*addr.ip()) && valid_id(device),
        "请填写本机私网地址和手机显示的设备标识"
    );
    let listener = TcpListener::bind(addr).context("无法监听，请检查本机私网 IP 与端口占用")?;
    listen_on(listener, device)
}
fn listen_on(listener: TcpListener, device: &str) -> Result<(Link, String)> {
    ensure!(valid_id(device), "设备标识无效");
    let (cfg, pin) = tls_host()?;
    let key = Zeroizing::new(random::<16>()?);
    let mut bytes = Zeroizing::new([0u8; 48]);
    bytes[..32].copy_from_slice(&pin);
    bytes[32..].copy_from_slice(&*key);
    let code = B64.encode(*bytes);
    let link = start_listener(listener, device, key, cfg, false)?;
    Ok((link, code))
}

// The sync service never shares a key, socket, or command queue with remote control.
pub(crate) fn sync_host(
    addr: SocketAddrV4,
    device: &str,
    key: [u8; 16],
    identity: &[u8],
) -> Result<(Link, [u8; 32])> {
    address(&addr.to_string())?;
    let (cfg, pin) = tls_identity(identity)?;
    let listener = TcpListener::bind(addr).context("同步地址不可用，请检查私网 IP 和端口")?;
    Ok((
        start_listener(listener, device, Zeroizing::new(key), cfg, true)?,
        pin,
    ))
}
fn start_listener(
    listener: TcpListener,
    device: &str,
    key: Secret,
    cfg: ServerConfig,
    sync: bool,
) -> Result<Link> {
    ensure!(valid_id(device), "设备标识无效");
    let cfg = Arc::new(cfg);
    listener.set_nonblocking(true)?;
    let (link, rt) = setup(
        Auth {
            device: device.into(),
            key,
        },
        sync,
    );
    std::thread::spawn(move || {
        let mut limits = Limits::default();
        while !rt.stop.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((tcp, SocketAddr::V4(source))) => {
                    let ip = *source.ip();
                    if !private(ip) || !limits.allow(ip, false) {
                        let _ = rt.events.try_send(Event::Rejected(
                            ip.to_string(),
                            "-".into(),
                            "来源受限或频繁连接，冷却 60 秒".into(),
                        ));
                        std::thread::sleep(Duration::from_millis(150));
                        continue;
                    }
                    let result = rt.serve(tcp, ip, cfg.clone(), &mut limits);
                    rt.clear();
                    let msg = result
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "已断开".into());
                    let _ = rt.events.try_send(Event::Down(msg));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80))
                }
                _ => break,
            }
        }
    });
    Ok(link)
}
pub fn connect(addr: SocketAddrV4, device: &str, code: &str) -> Result<Link> {
    ensure!(valid_id(device) && private(*addr.ip()), "设备或地址无效");
    let bytes = Zeroizing::new(B64.decode(code.trim()).context("配对码格式错误")?);
    ensure!(bytes.len() == 48, "请完整输入主机显示的 64 位配对码");
    let mut pin = [0; 32];
    pin.copy_from_slice(&bytes[..32]);
    let mut key = Zeroizing::new([0; 16]);
    key.copy_from_slice(&bytes[32..]);
    start_client(addr, device, key, pin, false)
}

pub(crate) fn sync_client(
    addr: SocketAddrV4,
    device: &str,
    key: [u8; 16],
    pin: [u8; 32],
) -> Result<Link> {
    address(&addr.to_string())?;
    start_client(addr, device, Zeroizing::new(key), pin, true)
}
fn start_client(
    addr: SocketAddrV4,
    device: &str,
    key: Secret,
    pin: [u8; 32],
    sync: bool,
) -> Result<Link> {
    ensure!(valid_id(device), "设备标识无效");
    let (link, rt) = setup(
        Auth {
            device: device.into(),
            key,
        },
        sync,
    );
    std::thread::spawn(move || {
        let mut backoff = 2;
        while !rt.stop.load(Ordering::Acquire) {
            let start = Instant::now();
            let result = rt.dial(addr, pin);
            rt.clear();
            if start.elapsed().as_secs() > 25 {
                backoff = 2
            }
            let reason = result
                .err()
                .map(|e| e.to_string())
                .unwrap_or_else(|| "已断开".into());
            let _ = rt
                .events
                .try_send(Event::Down(format!("{reason} · {backoff} 秒后重连")));
            for _ in 0..backoff * 10 {
                if rt.stop.load(Ordering::Acquire) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            backoff = (backoff * 2).min(if rt.sync { 15 } else { 60 });
        }
    });
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{Command, Intent};
    #[test]
    fn restrict_endpoints_rates_and_frames() {
        for s in [
            "ws://192.168.1.2:8463",
            "0.0.0.0:8443",
            "1.1.1.1:8000",
            "100.128.0.1:8000",
            "192.168.1.1:443",
        ] {
            assert!(address(s).is_err())
        }
        for s in ["wss://100.70.15.20:8765", "192.168.1.2:8765"] {
            assert!(address(s).is_ok())
        }
        let ip = Ipv4Addr::LOCALHOST;
        let mut l = Limits::default();
        for _ in 0..24 {
            assert!(l.allow(ip, true))
        }
        assert!(!l.allow(ip, true));
        assert!(!l.allow(ip, false));
        let auth = Auth {
            device: device().unwrap(),
            key: Zeroizing::new([6; 16]),
        };
        let mut tx = Channel::new(&auth, &[1; 32], "phone");
        let mut rx = Channel::new(&auth, &[1; 32], "phone");
        let text = tx.pack(&Wire::Heartbeat).unwrap().into_text().unwrap();
        assert!(rx.unpack(&text, now() + 30).is_err());
        assert!(rx
            .unpack(&text.replace("heartbeat", "status"), now())
            .is_err());
        assert!(Channel::new(&auth, &[2; 32], "phone")
            .unpack(&text, now())
            .is_err());
        assert!(Channel::new(&auth, &[1; 32], "host")
            .unpack(&text, now())
            .is_err());
        assert!(rx.unpack(&text, now()).is_ok());
        assert!(rx.unpack(&text, now()).is_err());
    }
    pub fn addr() -> SocketAddrV4 {
        let s = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, s.local_addr().unwrap().port())
    }
    fn peer(l: &Link) -> Peer {
        match l.rx.recv_timeout(Duration::from_secs(6)).unwrap() {
            Event::Up(p) => p,
            Event::Down(s) => panic!("{s}"),
            _ => panic!("鉴权失败"),
        }
    }
    #[test]
    fn tls_pair_roundtrip_and_cutoff() {
        let addr = addr();
        let id = device().unwrap();
        let (host, code) = listen(addr, &id).unwrap();
        let phone = connect(addr, &id, &code).unwrap();
        let p = peer(&phone);
        let h = peer(&host);
        p.send(Wire::Request {
            id: token().unwrap(),
            command: Command::Quick(Intent::Positions),
        })
        .unwrap();
        assert!(matches!(
            host.rx.recv_timeout(Duration::from_secs(4)),
            Ok(Event::Data(
                Wire::Request {
                    command: Command::Quick(Intent::Positions),
                    ..
                },
                _
            ))
        ));
        h.send(Wire::Receipt {
            id: "abc".into(),
            stage: "执行成功".into(),
            detail: "查询持仓".into(),
            confirm: None,
        })
        .unwrap();
        assert!(matches!(
            phone.rx.recv_timeout(Duration::from_secs(4)),
            Ok(Event::Data(Wire::Receipt { .. }, _))
        ));
        drop(host);
        assert!(!h.live());
        assert!(matches!(
            phone.rx.recv_timeout(Duration::from_secs(5)),
            Ok(Event::Down(_))
        ));
    }
    #[test]
    fn rejects_wrong_device_key_and_server_pin() {
        let addr = addr();
        let id = device().unwrap();
        let (_host, code) = listen(addr, &id).unwrap();
        for i in [0, 1, 2] {
            let mut raw = B64.decode(&code).unwrap();
            if i == 1 {
                raw[47] ^= 1
            } else if i == 2 {
                raw[0] ^= 1
            }
            let dev = if i == 0 {
                device().unwrap()
            } else {
                id.clone()
            };
            let phone = connect(addr, &dev, &B64.encode(raw)).unwrap();
            assert!(matches!(
                phone.rx.recv_timeout(Duration::from_secs(6)),
                Ok(Event::Down(_))
            ));
        }
    }
    #[test]
    fn reconnect_has_a_new_channel_and_no_stale_commands() {
        let addr = addr();
        let id = device().unwrap();
        let (host, code) = listen(addr, &id).unwrap();
        let phone = connect(addr, &id, &code).unwrap();
        let old = peer(&phone);
        let remote = peer(&host);
        remote.closed.store(true, Ordering::Release);
        assert!(matches!(
            host.rx.recv_timeout(Duration::from_secs(4)),
            Ok(Event::Down(_))
        ));
        assert!(matches!(
            phone.rx.recv_timeout(Duration::from_secs(4)),
            Ok(Event::Down(_))
        ));
        assert!(!old.live());
        assert!(old.send(Wire::Heartbeat).is_err());
        let new = peer(&phone);
        let fresh = peer(&host);
        assert!(!old.same(&new));
        assert!(!remote.same(&fresh));
        assert!(fresh.live() && new.live() && host.rx.try_recv().is_err());
    }
}
