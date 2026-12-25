//! One private, single-attempt enrollment socket. No Wire messages or account access here.
//! A successful, approved exchange hands the listener to the normal pinned control protocol.
use super::*;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::sync::mpsc::TryRecvError;

pub const LIFETIME: Duration = Duration::from_secs(120);
const ROUTE: &str = "/pair/v1";
const EXPORTER: &[u8] = b"EXPORTER-OKX-enrollment-v1";
const FAILURE: &str = "配对未通过，请检查地址并重新生成配对码";

pub fn digits() -> Result<Zeroizing<String>> {
    loop {
        let n = u32::from_be_bytes(random()?);
        if n < 4_200_000_000 {
            return Ok(Zeroizing::new(format!("{:08}", n % 100_000_000)));
        }
    }
}
pub fn valid_digits(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|c| c.is_ascii_digit())
}
pub fn invitation(addr: SocketAddrV4, token: &str) -> Zeroizing<String> {
    Zeroizing::new(format!("OKX-PAIR-1|{addr}|{token}"))
}
pub fn parse_invitation(text: &str) -> Result<(SocketAddrV4, Zeroizing<String>)> {
    ensure!(
        text.len() <= 80 && text.is_ascii(),
        "请扫描本应用的配对二维码"
    );
    let (host, secret) = text
        .strip_prefix("OKX-PAIR-1|")
        .and_then(|s| s.split_once('|'))
        .context("请扫描本应用的配对二维码")?;
    let addr = address(host)?;
    ensure!(
        host == addr.to_string()
            && !addr.ip().is_loopback()
            && secret.len() == 22
            && B64.decode(secret).is_ok_and(|v| v.len() == 16),
        "二维码内容无效，请重新生成"
    );
    Ok((addr, Zeroizing::new(secret.to_owned())))
}
pub fn qr(text: &str) -> Result<slint::Image> {
    let qr = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M)
        .map_err(|_| anyhow!("生成二维码失败"))?;
    let modules = qr.width() + 8;
    let scale = 6;
    let n = modules * scale;
    let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(n as u32, n as u32);
    for (i, pixel) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i % n / scale, i / n / scale);
        let black = (4..modules - 4).contains(&x)
            && (4..modules - 4).contains(&y)
            && qr[(x - 4, y - 4)] == qrcode::Color::Dark;
        *pixel = [if black { 0 } else { 255 }; 3].into();
    }
    Ok(slint::Image::from_rgb8(buf))
}

pub enum Progress {
    Confirm { device: String, ip: String },
    Ready { link: Link, device: String },
    Failed(&'static str),
}
struct Guard {
    cancelled: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
    deadline: Instant,
}
impl Guard {
    fn check(&self) -> Result<()> {
        ensure!(
            !self.cancelled.load(Ordering::Acquire) && Instant::now() < self.deadline,
            "配对已取消或超时"
        );
        Ok(())
    }
    fn track(&self, tcp: &TcpStream) -> Result<()> {
        tcp.set_nonblocking(false)?;
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(Duration::from_secs(6)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(6)))?;
        *self.socket.lock().map_err(|_| anyhow!(FAILURE))? = Some(tcp.try_clone()?);
        self.check()
    }
}
pub struct Job {
    guard: Arc<Guard>,
    pub rx: Receiver<Progress>,
    confirm: Option<SyncSender<()>>,
}
impl Job {
    pub fn approve(&mut self) -> Result<()> {
        self.guard.check()?;
        self.confirm
            .take()
            .context("配对已结束")?
            .try_send(())
            .map_err(|_| anyhow!("配对已失效"))
    }
    pub fn remaining(&self) -> u64 {
        self.guard
            .deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.guard.cancelled.store(true, Ordering::Release);
        if let Ok(mut slot) = self.guard.socket.lock() {
            if let Some(tcp) = slot.take() {
                let _ = tcp.shutdown(Shutdown::Both);
            }
        }
    }
}
fn start(
    deadline: Instant,
    run: impl FnOnce(&Guard, &SyncSender<Progress>, Receiver<()>) -> Result<Progress> + Send + 'static,
) -> Job {
    let guard = Arc::new(Guard {
        cancelled: AtomicBool::new(false),
        socket: Mutex::new(None),
        deadline,
    });
    let (tx, rx) = sync_channel(2);
    let (confirm, reply) = sync_channel(1);
    let worker = guard.clone();
    std::thread::spawn(move || {
        let result = run(&worker, &tx, reply);
        if worker.check().is_ok() {
            let _ = tx.try_send(result.unwrap_or(Progress::Failed(FAILURE)));
        }
    });
    Job {
        guard,
        rx,
        confirm: Some(confirm),
    }
}
fn options() -> Option<WebSocketConfig> {
    Some(
        WebSocketConfig::default()
            .max_message_size(Some(256))
            .max_frame_size(Some(256))
            .write_buffer_size(0),
    )
}
fn receive<S: Read + Write>(ws: &mut WebSocket<S>) -> Result<tungstenite::Bytes> {
    match ws.read()? {
        Message::Binary(data) if !data.is_empty() && data.len() <= 256 => Ok(data),
        _ => bail!(FAILURE),
    }
}
fn send<S: Read + Write>(ws: &mut WebSocket<S>, bytes: &[u8]) -> Result<()> {
    ws.send(Message::Binary(bytes.to_vec().into()))?;
    Ok(())
}
// A = phone, B = desktop. The short code never goes on the wire. Confirmation
// is directional and bound to both this specific TLS connection and the device.
fn prove<S: Read + Write>(
    ws: &mut WebSocket<S>,
    host: bool,
    secret: &str,
    device: &str,
    binding: &[u8; 32],
) -> Result<()> {
    let password = Password::new(secret.as_bytes());
    let a = Identity::new(device.as_bytes());
    let b = Identity::new(binding);
    let (state, msg) = if host {
        Spake2::<Ed25519Group>::start_b(&password, &a, &b)
    } else {
        Spake2::<Ed25519Group>::start_a(&password, &a, &b)
    };
    send(ws, &msg)?;
    let peer = receive(ws)?;
    ensure!(peer.len() == msg.len(), FAILURE);
    let shared = Zeroizing::new(state.finish(&peer).map_err(|_| anyhow!(FAILURE))?);
    let key = hmac::Key::new(hmac::HMAC_SHA256, &shared);
    let (send_label, check_label) = if host {
        ("okx-host-v1", "okx-phone-v1")
    } else {
        ("okx-phone-v1", "okx-host-v1")
    };
    let message = |role: &str| [role.as_bytes(), binding, device.as_bytes()].concat();
    let tag = hmac::sign(&key, &message(send_label));
    if !host {
        send(ws, tag.as_ref())?;
    }
    hmac::verify(&key, &message(check_label), &receive(ws)?).map_err(|_| anyhow!(FAILURE))?;
    if host {
        send(ws, tag.as_ref())?;
    }
    Ok(())
}
pub fn host(addr: SocketAddrV4, secret: Zeroizing<String>) -> Result<Job> {
    ensure!(
        private(*addr.ip()) && addr.port() >= 1024 && (valid_digits(&secret) || secret.len() == 22),
        "请填写本机私网地址和有效配对码"
    );
    let listener = TcpListener::bind(addr).context("无法开启配对，请检查本机私网地址和端口占用")?;
    listener.set_nonblocking(true)?;
    let (cfg, _) = tls_host()?;
    Ok(start(Instant::now() + LIFETIME, move |guard, tx, reply| {
        let (mut tcp, ip) = loop {
            guard.check()?;
            match listener.accept() {
                Ok((tcp, SocketAddr::V4(src))) if private(*src.ip()) => break (tcp, *src.ip()),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(60))
                }
                _ => bail!(FAILURE),
            }
        };
        guard.track(&tcp)?;
        let mut tls = ServerConnection::new(Arc::new(cfg))?;
        while tls.is_handshaking() {
            guard.check()?;
            tls.complete_io(&mut tcp)?;
        }
        let binding = tls.export_keying_material([0u8; 32], EXPORTER, None)?;
        #[allow(clippy::result_large_err)]
        let callback =
            |req: &Request, res: Response| -> std::result::Result<Response, ErrorResponse> {
                if !req.headers().contains_key("origin")
                    && req
                        .uri()
                        .path_and_query()
                        .is_some_and(|p| p.as_str() == ROUTE)
                {
                    Ok(res)
                } else {
                    let mut err = ErrorResponse::new(None);
                    *err.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                    Err(err)
                }
            };
        let mut ws =
            tungstenite::accept_hdr_with_config(StreamOwned::new(tls, tcp), callback, options())
                .map_err(|_| anyhow!(FAILURE))?;
        let device = String::from_utf8(receive(&mut ws)?.to_vec())?;
        ensure!(valid_id(&device), FAILURE);
        prove(&mut ws, true, &secret, &device, &binding)?;
        guard.check()?;
        tx.try_send(Progress::Confirm {
            device: device.clone(),
            ip: ip.to_string(),
        })
        .map_err(|_| anyhow!(FAILURE))?;
        loop {
            guard.check()?;
            match reply.try_recv() {
                Ok(()) => break,
                Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(50)),
                _ => bail!(FAILURE),
            }
        }
        guard.check()?;
        let (link, code) = listen_on(listener, &device)?;
        let code = Zeroizing::new(code);
        send(&mut ws, code.as_bytes())?;
        ensure!(receive(&mut ws)?.as_ref() == b"paired", FAILURE);
        Ok(Progress::Ready { link, device })
    }))
}
pub fn phone(
    addr: SocketAddrV4,
    secret: Zeroizing<String>,
    device: String,
    deadline: Instant,
) -> Result<Job> {
    ensure!(
        private(*addr.ip())
            && addr.port() >= 1024
            && valid_id(&device)
            && (valid_digits(&secret) || secret.len() == 22),
        "配对参数无效"
    );
    Ok(start(
        deadline.min(Instant::now() + LIFETIME),
        move |guard, _, _| {
            guard.check()?;
            let mut tcp =
                TcpStream::connect_timeout(&SocketAddr::V4(addr), Duration::from_secs(5))?;
            guard.track(&tcp)?;
            let cfg = ClientConfig::builder_with_provider(Arc::new(tls_provider()))
                .with_protocol_versions(&[&rustls::version::TLS13])?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(Pin::PairingOnly))
                .with_no_client_auth();
            let mut tls = ClientConnection::new(
                Arc::new(cfg),
                ServerName::from(std::net::IpAddr::V4(*addr.ip())),
            )?;
            while tls.is_handshaking() {
                guard.check()?;
                tls.complete_io(&mut tcp)?;
            }
            let binding = tls.export_keying_material([0u8; 32], EXPORTER, None)?;
            let req = format!("wss://{addr}{ROUTE}").into_client_request()?;
            let (mut ws, _) = client_with_config(req, StreamOwned::new(tls, tcp), options())
                .map_err(|_| anyhow!(FAILURE))?;
            send(&mut ws, device.as_bytes())?;
            prove(&mut ws, false, &secret, &device, &binding)?;
            ws.get_ref().sock.set_read_timeout(Some(LIFETIME))?;
            let code = Zeroizing::new(String::from_utf8(receive(&mut ws)?.to_vec())?);
            guard.check()?;
            ensure!(code.len() == 64, FAILURE);
            send(&mut ws, b"paired")?;
            let link = connect(addr, &device, &code)?;
            Ok(Progress::Ready { link, device })
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn addr() -> SocketAddrV4 {
        let SocketAddr::V4(a) = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
        else {
            unreachable!()
        };
        a
    }
    fn wait(job: &Job) -> Progress {
        job.rx.recv_timeout(Duration::from_secs(8)).unwrap()
    }
    #[test]
    fn qr_roundtrip_rejects_foreign_and_public_payloads() {
        let secret = token().unwrap();
        let addr = address("100.80.1.2:8443").unwrap();
        let payload = invitation(addr, &secret);
        let rgb = qr(&payload).unwrap().to_rgb8().unwrap();
        let pixels = rgb
            .as_bytes()
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[0])
            .collect::<Vec<_>>();
        let mut decoder = quircs::Quirc::default();
        let read = decoder
            .identify(rgb.width() as usize, rgb.height() as usize, &pixels)
            .next()
            .unwrap()
            .unwrap()
            .decode()
            .unwrap()
            .payload;
        let (a, k) = parse_invitation(std::str::from_utf8(&read).unwrap()).unwrap();
        assert_eq!(a, addr);
        assert_eq!(*k, secret);
        for bad in [
            "https://example.org",
            "OKX-PAIR-1|192.168.1.2:8040|bad",
            &payload.replace("100.80.1.2", "8.8.8.8"),
            &payload.replace("100.80.1.2", "127.0.0.1"),
            &format!("{}|extra", payload.as_str()),
        ] {
            assert!(parse_invitation(bad).is_err());
        }
    }
    #[test]
    fn both_modes_require_consent_then_upgrade_to_pinned_control() {
        for secret in [digits().unwrap(), Zeroizing::new(token().unwrap())] {
            let a = addr();
            let device = device().unwrap();
            let mut computer = host(a, secret.clone()).unwrap();
            let mobile = phone(a, secret, device.clone(), Instant::now() + LIFETIME).unwrap();
            assert!(matches!(wait(&computer),Progress::Confirm{device:d,..} if d==device));
            assert!(mobile.rx.try_recv().is_err());
            computer.approve().unwrap();
            assert!(computer.approve().is_err());
            let Progress::Ready { link: server, .. } = wait(&computer) else {
                panic!("not approved")
            };
            let Progress::Ready { link: client, .. } = wait(&mobile) else {
                panic!("no client")
            };
            drop((mobile, computer));
            assert!(
                matches!(server.rx.recv_timeout(Duration::from_secs(5)),Ok(Event::Up(p)) if p.device==device)
            );
            assert!(matches!(
                client.rx.recv_timeout(Duration::from_secs(5)),
                Ok(Event::Up(_))
            ));
        }
    }
    #[test]
    fn wrong_code_timeout_and_cancel_never_admit_a_phone() {
        let a = addr();
        let computer = host(a, Zeroizing::new("01234567".into())).unwrap();
        let client = phone(
            a,
            Zeroizing::new("01234568".into()),
            device().unwrap(),
            Instant::now() + LIFETIME,
        )
        .unwrap();
        assert!(matches!(wait(&computer), Progress::Failed(_)));
        assert!(matches!(wait(&client), Progress::Failed(_)));
        assert!(computer
            .rx
            .recv_timeout(Duration::from_millis(100))
            .is_err());
        let a = addr();
        let pin = digits().unwrap();
        let server = host(a, pin.clone()).unwrap();
        let client = phone(a, pin, device().unwrap(), Instant::now() + LIFETIME).unwrap();
        assert!(matches!(wait(&server), Progress::Confirm { .. }));
        drop(server);
        assert!(matches!(wait(&client), Progress::Failed(_)));
        let expired = phone(a, digits().unwrap(), device().unwrap(), Instant::now()).unwrap();
        assert_eq!(expired.remaining(), 0);
        assert!(expired.rx.recv_timeout(Duration::from_secs(1)).is_err());
    }
}
