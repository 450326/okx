//! A short-lived WSS credential authenticates account login. The approved
//! device then switches to an independent, random reconnect credential.
use super::*;
use crate::remote::{
    link::{Event, Link, Peer},
    Wire,
};
use zeroize::Zeroizing;

const INVITE: &str = "OKX-S1|";
const EXPIRED: &str = "登录码已失效，请在电脑上重新生成";
const BAD: &str = "同步消息无效";
const TTL: Duration = Duration::from_secs(120);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Message {
    Claim { device: String, key: [u8; 16] },
    Accepted { account: String },
    Ready,
    Image(Box<Image>),
    Ack { turn: u64, revision: u64 },
}

fn send(peer: &Peer, m: Message) -> Result<()> {
    let raw = Zeroizing::new(serde_json::to_vec(&m)?);
    ensure!(raw.len() <= account::MAX, "账本过大，无法同步");
    peer.send(Wire::Ledger(B64.encode(&*raw)))
}

struct Invite {
    address: SocketAddrV4,
    salt: [u8; 16],
    pin: [u8; 32],
}
impl Invite {
    fn text(&self) -> String {
        let mut bin = self.address.ip().octets().to_vec();
        bin.extend(self.address.port().to_be_bytes());
        bin.extend(self.pin);
        bin.extend(self.salt);
        format!("{INVITE}{}", B64.encode(bin))
    }
    fn parse(text: &str) -> Result<Self> {
        ensure!(text.len() == INVITE.len() + 72, EXPIRED);
        let buf = B64
            .decode(text.strip_prefix(INVITE).context(EXPIRED)?)
            .context(EXPIRED)?;
        ensure!(buf.len() == 54, EXPIRED);
        let ip = std::net::Ipv4Addr::from(<[u8; 4]>::try_from(&buf[..4])?);
        ensure!(!ip.is_loopback() || cfg!(test), EXPIRED);
        let addr = SocketAddrV4::new(ip, u16::from_be_bytes(buf[4..6].try_into()?));
        Ok(Self {
            address: link::address(&addr.to_string())?,
            pin: buf[6..38].try_into()?,
            salt: buf[38..].try_into()?,
        })
    }
    fn credentials(&self, name: &str, pass: &str) -> Result<(String, [u8; 16])> {
        let key = account::password_key(name, pass, &self.salt, b"invite")?;
        Ok((B64.encode(&self.salt[..9]), key[..16].try_into()?))
    }
}

enum Pair {
    Hosting {
        invite: Invite,
        candidate: Option<Access>,
        approved: bool,
    },
    Joining {
        name: String,
        pass: Zeroizing<String>,
        invite: Invite,
        access: Access,
        remember: bool,
    },
    Finishing,
}

#[derive(Default)]
pub(super) struct Channel {
    link: Option<Link>,
    peer: Option<Peer>,
    pair: Option<Pair>,
    expires: Option<Instant>,
    retry: Option<Instant>,
    last_send: Option<(u64, Instant)>,
    pub confirmed: u64,
    pub status: String,
    pub last_sync: i64,
}
impl Channel {
    pub fn connected(&self) -> bool {
        self.pair.is_none() && self.peer.as_ref().is_some_and(Peer::live)
    }
    pub fn pairing(&self) -> bool {
        self.pair.is_some()
    }
    pub fn candidate(&self) -> String {
        if let Some(Pair::Hosting {
            candidate: Some(c),
            approved: false,
            ..
        }) = &self.pair
        {
            format!(
                "{} · {}",
                c.device,
                self.peer.as_ref().map_or("", |p| p.ip.as_str())
            )
        } else {
            String::new()
        }
    }
    pub fn joining_id(&self) -> &str {
        if let Some(Pair::Joining { access, .. }) = &self.pair {
            &access.device
        } else {
            ""
        }
    }
    pub fn reset(&mut self, message: &str) {
        *self = Self {
            status: message.to_owned(),
            ..Default::default()
        };
    }
    pub fn host(&mut self, account: &Account, pass: &str) -> Result<String> {
        let st = &account.state;
        ensure!(
            st.host() && st.access.is_none() && st.writer(),
            "该账号已有绑定设备"
        );
        let mut invite = Invite {
            address: st.address,
            salt: link::random()?,
            pin: [0; 32],
        };
        let (device, key) = invite.credentials(account.name(), pass)?;
        let (socket, pin) = link::sync_host(
            st.address,
            &device,
            key,
            st.private.as_deref().context(BAD)?,
        )?;
        invite.pin = pin;
        let text = invite.text();
        self.link = Some(socket);
        self.pair = Some(Pair::Hosting {
            invite,
            candidate: None,
            approved: false,
        });
        self.expires = Some(Instant::now() + TTL);
        self.status = "请在手机输入同一账号密码，扫码登录。二维码两分钟有效。".into();
        Ok(text)
    }

    pub fn join(
        &mut self,
        text: &str,
        name: String,
        pass: Zeroizing<String>,
        remember: bool,
        pending: Option<&Account>,
    ) -> Result<()> {
        let invite = Invite::parse(text)?;
        let (device, key) = invite.credentials(&name, &pass)?;
        let access = if let Some(a) = pending {
            let access = a.state.access.as_ref().context(BAD)?;
            ensure!(
                a.state.pending() && a.name() == name && invite.pin == access.pin,
                "请扫描原电脑的登录码"
            );
            access.clone()
        } else {
            Access {
                device: link::device()?,
                key: link::random()?,
                pin: invite.pin,
            }
        };
        self.reset("");
        self.link = Some(link::sync_client(invite.address, &device, key, invite.pin)?);
        self.pair = Some(Pair::Joining {
            name,
            pass,
            invite,
            access,
            remember,
        });
        self.expires = Some(Instant::now() + TTL);
        self.status = "正在登录电脑上的本地账号".into();
        Ok(())
    }

    pub fn approve(&mut self, account: &Account) -> Result<()> {
        let Some(Pair::Hosting {
            approved,
            candidate: Some(_),
            ..
        }) = &mut self.pair
        else {
            bail!(EXPIRED)
        };
        ensure!(
            !*approved && self.expires.is_some_and(|until| Instant::now() < until),
            EXPIRED
        );
        send(
            self.peer.as_ref().context(EXPIRED)?,
            Message::Accepted {
                account: account.state.image.id.clone(),
            },
        )?;
        *approved = true;
        self.status = "正在等待手机保存登录凭据".into();
        Ok(())
    }
    fn resume(&mut self, account: &Account) -> Result<()> {
        let st = &account.state;
        let Some(access) = st.access.as_ref() else {
            return Ok(());
        };
        if self.link.is_some()
            || st.paused
            || self.retry.is_some_and(|after| Instant::now() < after)
        {
            return Ok(());
        }
        self.retry = Some(Instant::now() + Duration::from_secs(4));
        let socket = if let Some(pk) = &st.private {
            let (socket, pin) = link::sync_host(st.address, &access.device, access.key, pk)?;
            ensure!(pin == access.pin, "同步身份不匹配");
            socket
        } else {
            link::sync_client(st.address, &access.device, access.key, access.pin)?
        };
        self.link = Some(socket);
        self.status = "等待另一台设备上线".into();
        Ok(())
    }

    // Returning true means the visible book or its trading authority changed.
    pub fn poll(
        &mut self,
        store: &Store,
        active: &mut Option<Account>,
        allow_pair: bool,
    ) -> Result<bool> {
        if self.expires.is_some_and(|until| Instant::now() >= until) {
            bail!(EXPIRED)
        }
        if self.pairing() {
            ensure!(allow_pair, "账号状态变化，已取消配对");
        } else if let Some(a) = active.as_ref() {
            self.resume(a)?;
        }

        for _ in 0..8 {
            let Some(socket) = self.link.as_ref() else {
                break;
            };
            let event = match socket.rx.try_recv() {
                Ok(v) => v,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => bail!("同步已断开，等待重连"),
            };
            match event {
                Event::Up(p) => {
                    self.last_send = None;
                    self.confirmed = 0;
                    if let Some(Pair::Joining { access, .. }) = &self.pair {
                        send(
                            &p,
                            Message::Claim {
                                device: access.device.clone(),
                                key: access.key,
                            },
                        )?;
                        self.status = "请在电脑核对手机标识并确认登录".into();
                    } else {
                        self.status = "已连接，等待对账".into();
                    }
                    self.peer = Some(p);
                }
                Event::Down(_) | Event::Rejected(_, _, _) => {
                    // A pending phone may try its reconnect key while the owner is
                    // showing a fresh QR. A failed handshake must not cancel that QR.
                    if self.peer.is_none() && matches!(self.pair, Some(Pair::Hosting { .. })) {
                        continue;
                    }
                    self.peer = None;
                    self.last_send = None;
                    if let Some(kind) = &self.pair {
                        match kind {
                            Pair::Finishing => self.reset("等待电脑发送账本"),
                            _ => bail!("登录未完成，请检查私网地址、账号和密码后重新扫码"),
                        }
                        break;
                    }
                    self.status = "连接已断开，等待自动重连".into();
                }
                Event::Emergency(..) => bail!(BAD),
                Event::Data(wire, _) => {
                    let Wire::Ledger(body) = wire else { bail!(BAD) };
                    let raw = Zeroizing::new(B64.decode(body).context(BAD)?);
                    ensure!(raw.len() <= account::MAX, BAD);
                    let message = serde_json::from_slice::<Message>(&raw).context(BAD)?;
                    let peer = self.peer.as_ref().context(BAD)?;
                    match (&mut self.pair, message) {
                        (
                            Some(Pair::Hosting {
                                invite,
                                candidate,
                                approved: false,
                            }),
                            Message::Claim { device, key },
                        ) => {
                            ensure!(
                                candidate.is_none()
                                    && device.len() == 12
                                    && B64.decode(&device).is_ok_and(|v| v.len() == 9),
                                BAD
                            );
                            *candidate = Some(Access {
                                device,
                                key,
                                pin: invite.pin,
                            });
                            self.status = "请核对手机标识。确认后，手机接管模拟交易。".into();
                        }
                        (
                            Some(Pair::Joining {
                                name,
                                pass,
                                invite,
                                access,
                                remember,
                            }),
                            Message::Accepted { account },
                        ) => {
                            ensure!(account.len() == 22, BAD);
                            if let Some(a) = active.as_mut() {
                                ensure!(
                                    a.state.pending()
                                        && account == a.state.image.id
                                        && name == a.name(),
                                    "同步账号不匹配"
                                );
                                let mut state = a.state.clone();
                                state.address = invite.address;
                                state.paused = false;
                                a.save(store, state)?;
                            } else {
                                let state = State {
                                    image: Image {
                                        id: account,
                                        turn: 0,
                                        revision: 0,
                                        book: Book {
                                            balance: D::ZERO,
                                            ..Default::default()
                                        },
                                        prefs: Preferences::blank(),
                                    },
                                    address: invite.address,
                                    private: None,
                                    access: Some(access.clone()),
                                    handing_over: false,
                                    last_sync: 0,
                                    paused: false,
                                };
                                let a = Account::create(store, name.clone(), pass, state)?;
                                *active = Some(a);
                            }
                            let remembered =
                                !*remember || active.as_ref().context(BAD)?.remember(store).is_ok();
                            self.pair = Some(Pair::Finishing);
                            if send(peer, Message::Ready).is_err() {
                                self.reset("请等待重连或在电脑重新生成登录码");
                            } else if !remembered {
                                self.status = "登录凭据未保存，下次请手动登录".into();
                            } else {
                                self.status = "等待电脑发送账本".into();
                            }
                            return Ok(true);
                        }
                        (
                            Some(Pair::Hosting {
                                candidate: Some(access),
                                approved: true,
                                ..
                            }),
                            Message::Ready,
                        ) => {
                            let a = active.as_mut().context(BAD)?;
                            let mut next = a.state.clone();
                            ensure!(next.host() && next.access.is_none(), BAD);
                            next.access = Some(access.clone());
                            next.paused = false;
                            // Persist the loss of write authority before the new peer can connect.
                            next.transfer()?;
                            a.save(store, next)?;
                            self.reset("已绑定，等待手机连接");
                            self.retry = Some(Instant::now() + Duration::from_millis(300));
                            return Ok(true);
                        }
                        (None, Message::Image(image)) => {
                            let a = active.as_mut().context(BAD)?;
                            let (turn, rev) = (image.turn, image.revision);
                            let accepted = a.accept(store, *image)?;
                            self.last_sync = crate::book::now();
                            self.status = "已同步".into();
                            // A failed ACK cannot undo an already committed snapshot.
                            if send(
                                peer,
                                Message::Ack {
                                    turn,
                                    revision: rev,
                                },
                            )
                            .is_err()
                            {
                                self.reset("等待重新对账");
                            }
                            if accepted {
                                return Ok(true);
                            }
                        }
                        (None, Message::Ack { turn, revision }) => {
                            let a = active.as_mut().context(BAD)?;
                            ensure!(
                                revision <= a.state.image.revision && turn <= a.state.image.turn,
                                BAD
                            );
                            a.ack(store, turn, revision)?;
                            self.confirmed = self.confirmed.max(revision);
                            self.last_sync = crate::book::now();
                            self.status = "已同步".into();
                        }
                        _ => bail!(BAD),
                    }
                }
            }
        }
        if self.connected() {
            let a = active.as_ref().context(BAD)?;
            let latest = &a.state.image;
            if (a.state.writer() || a.state.handing_over)
                && latest.revision > self.confirmed
                && self.last_send.is_none_or(|(rev, at)| {
                    at.elapsed().as_secs() >= if rev == latest.revision { 12 } else { 4 }
                })
            {
                send(
                    self.peer.as_ref().context(BAD)?,
                    Message::Image(Box::new(latest.clone())),
                )?;
                self.last_send = Some((latest.revision, Instant::now()));
                self.status = "正在对账".into();
            }
        }
        Ok(false)
    }
    pub fn backoff(&mut self) {
        self.retry = Some(Instant::now() + Duration::from_secs(10));
    }
    pub fn refresh(&mut self) {
        self.confirmed = 0;
        self.last_send = None;
    }
}
