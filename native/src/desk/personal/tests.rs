use super::*;
use network::Channel;
use std::{net::TcpListener, path::PathBuf, thread::sleep};

const NAME: &str = "桌面_01";
const PASS: &str = "test-password-only";
struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("personal-{}", link::token().unwrap())))
    }
    fn open(&self) -> Store {
        Store::open(&self.0).unwrap()
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn desktop(s: &Store) -> Result<Account> {
    let address = TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .to_string()
        .parse()?;
    let image = Image {
        id: link::token()?,
        turn: 0,
        revision: 1,
        book: Book::default(),
        prefs: Preferences::blank(),
    };
    Account::create(
        s,
        NAME.into(),
        PASS,
        State {
            image,
            address,
            private: Some(link::generate_identity()?),
            access: None,
            handing_over: false,
            last_sync: 0,
            paused: false,
        },
    )
}
fn trade(a: &mut Account, s: &Store) -> Result<()> {
    let mut book = a.state.image.book.clone();
    let order = Order {
        market: "0:BTC-USDT-SWAP".into(),
        long: true,
        leverage: 5,
        qty: D::ONE,
        ..Default::default()
    };
    book.place(order.clone(), D::from(100))?;
    book.place(
        Order {
            limit: Some(D::from(80)),
            ..order
        },
        D::from(100),
    )?;
    book.sample_equity(crate::book::now());
    let mut prefs = a.state.image.prefs.clone();
    prefs.stars.insert("0:BTC-USDT-SWAP".into());
    prefs.language = 1;
    a.update(s, &book, &prefs)
}

#[test]
fn saved_paper_capital_and_share_fills_are_scoped_to_the_local_account() -> Result<()> {
    let dir = TestDir::new();
    let s = dir.open();
    let mut pc = desktop(&s)?;
    let mut b = pc.state.image.book.clone();
    b.adjust_capital(D::from(12345))?;
    b.transfer(D::from(10), false)?;
    let key = "5:sz000001";
    let (cny, fx) = (D::from(14), D::from(7));
    let q = b.quote_share(key, false, share::Cash::Usdt, "100", cny, fx)?;
    b.swap_share(key, &q, cny, fx)?;
    let mut prefs = pc.state.image.prefs.clone();
    prefs.stars.insert(key.into());
    pc.update(&s, &b, &prefs)?;
    let reloaded = Account::load(&s, Some((NAME, PASS)))?;
    let saved = &reloaded.state.image.book;
    assert_eq!(saved.free(), D::from(12235));
    assert_eq!(saved.reset_book().balance, D::from(12345));
    assert_eq!(saved.share_available(key, true), q.receive);
    assert_eq!(saved.history.len(), 3);
    assert_eq!(
        s.get::<Book>("book")?.unwrap().balance,
        Book::default().balance
    );
    Ok(())
}

#[test]
fn leveraged_shares_and_options_survive_account_reload() -> Result<()> {
    use crate::{
        book::{
            listed::{Action, Trade},
            now, Kind,
        },
        derivatives::{Product, Quote, Venue},
    };
    let dir = TestDir::new();
    let store = dir.open();
    let mut pc = desktop(&store)?;
    let mut b = pc.state.image.book.clone();
    let t = now();
    let key = share::contract("5:sh600519");
    b.place(
        Order {
            market: key,
            qty: 2.into(),
            kind: Kind::Swap,
            long: false,
            leverage: 10,
            ..Default::default()
        },
        200.into(),
    )?;
    let quote = Quote {
        venue: Venue::Taifex,
        root: "TXO".into(),
        symbol: "TXO-202701-30000-P".into(),
        face: 50.into(),
        strike: 30000.into(),
        price: 100.into(),
        fx: 32.into(),
        at: t,
        expiry: t + 3600,
        product: Product::Put,
    };
    b.execute_listed(
        &Trade {
            quote,
            qty: 2,
            action: Action::Open {
                long: true,
                leverage: 1,
            },
        },
        t,
    )?;
    pc.update(&store, &b, &pc.state.image.prefs.clone())?;
    let loaded = Account::load(&store, Some((NAME, PASS)))?;
    let saved = &loaded.state.image.book;
    assert_eq!(saved.listed, b.listed);
    assert_eq!(saved.free(), b.free());
    assert_eq!(saved.positions.len(), 1);
    assert_eq!(saved.used(), D::new(3525, 1));
    assert_eq!(saved.history.len(), 2);
    assert!(store.get::<Book>("book")?.unwrap().listed.is_empty());
    Ok(())
}

#[test]
fn login_is_local_encrypted_and_stale_writers_fail() -> Result<()> {
    let dir = TestDir::new();
    let s = dir.open();
    let mut pc = desktop(&s)?;
    assert!(Account::load(&s, None).is_err());
    assert!(Account::load(&s, Some((NAME, "wrong-password"))).is_err());
    assert!(Account::load(&s, Some(("其他人", PASS))).is_err());
    pc.remember(&s)?;
    let mut stale = Account::load(&s, None)?;
    trade(&mut pc, &s)?;
    assert!(trade(&mut stale, &s).is_err());
    let row = s
        .get::<serde_json::Value>(account::ROW)?
        .unwrap()
        .to_string();
    for secret in [PASS, "BTC-USDT", "positions", &pc.state.image.id] {
        assert!(!row.contains(secret));
    }
    Account::forget(&s)?;
    assert!(Account::load(&s, None).is_err());
    let fresh = Account::load(&s, Some((NAME, PASS)))?;
    assert_eq!(fresh.state.image.book.pending.len(), 1);
    assert!(s.get::<Book>("book")?.unwrap().positions.is_empty());
    Ok(())
}

#[test]
fn handoff_survives_lost_ack_and_does_not_replay_orders() -> Result<()> {
    let pd = TestDir::new();
    let md = TestDir::new();
    let (p, m) = (pd.open(), md.open());
    let mut pc = desktop(&p)?;
    let mut st = pc.state.clone();
    st.access = Some(Access {
        device: link::device()?,
        key: link::random()?,
        pin: link::random()?,
    });
    let mut initial = st.clone();
    initial.private = None;
    initial.image.revision = 0;
    let mut phone = Account::create(&m, NAME.into(), PASS, initial)?;
    assert!(trade(&mut phone, &m).is_err());
    st.transfer()?;
    pc.save(&p, st)?;
    drop(pc);
    let mut pc = Account::load(&p, Some((NAME, PASS)))?;
    assert!(pc.state.handing_over);
    assert!(trade(&mut pc, &p).is_err());
    let grant = pc.state.image.clone();
    assert!(phone.accept(&m, grant.clone())?);
    trade(&mut phone, &m)?;
    assert!(!phone.accept(&m, grant.clone())?);
    assert!(phone.state.writer());
    let next = phone.state.image.clone();
    let mut invalid = next.clone();
    invalid.book.pending[0].limit = None;
    assert!(pc.accept(&p, invalid).is_err());
    let mut invalid = next.clone();
    invalid.id = link::token()?;
    assert!(pc.accept(&p, invalid).is_err());
    let mut invalid = next.clone();
    invalid.turn += 2;
    assert!(pc.accept(&p, invalid).is_err());
    assert!(pc.accept(&p, next.clone())?);
    assert!(!pc.state.handing_over);
    assert!(!pc.accept(&p, next.clone())?);
    let mut returning = phone.state.clone();
    returning.transfer()?;
    phone.save(&m, returning)?;
    assert!(pc.accept(&p, phone.state.image.clone())?);
    assert!(pc.state.writer() && !phone.state.writer());
    assert!(!pc.accept(&p, next)?);
    assert_eq!(pc.state.image.book.positions.len(), 1);
    assert_eq!(pc.state.image.book.pending.len(), 1);
    assert!(trade(&mut phone, &m).is_err());
    Ok(())
}

struct Device {
    s: Store,
    a: Option<Account>,
    c: Channel,
}
impl Device {
    fn tick(&mut self) -> Result<()> {
        self.c.poll(&self.s, &mut self.a, true)?;
        Ok(())
    }
    fn state(&self) -> &State {
        &self.a.as_ref().unwrap().state
    }
}
fn wait_for(
    pc: &mut Device,
    m: &mut Device,
    done: impl Fn(&Device, &Device) -> bool,
) -> Result<()> {
    let start = Instant::now();
    while !done(pc, m) {
        ensure!(
            start.elapsed() < Duration::from_secs(30),
            "pc={} mobile={}",
            pc.c.status,
            m.c.status
        );
        pc.tick()?;
        m.tick()?;
        sleep(Duration::from_millis(16));
    }
    Ok(())
}

#[test]
fn wss_phone_trades_while_pc_off_and_reconciles_on_restart() -> Result<()> {
    let pd = TestDir::new();
    let md = TestDir::new();
    let s = pd.open();
    let desktop = desktop(&s)?;
    desktop.remember(&s)?;
    let mut pc = Device {
        s,
        a: Some(desktop),
        c: Channel::default(),
    };
    let mut m = Device {
        s: md.open(),
        a: None,
        c: Channel::default(),
    };
    let text = pc.c.host(pc.a.as_ref().unwrap(), PASS)?;
    assert!(text.len() < 96 && !text.contains(NAME) && !text.contains(PASS));
    m.c.join(&text, NAME.into(), Zeroizing::new(PASS.into()), true, None)?;
    wait_for(&mut pc, &mut m, |p, _| !p.c.candidate().is_empty())?;
    assert!(pc.c.candidate().contains(m.c.joining_id()));
    assert!(pc.state().writer() && m.a.is_none() && !Account::exists(&m.s)?);
    pc.c.approve(pc.a.as_ref().unwrap())?;
    wait_for(&mut pc, &mut m, |p, m| {
        m.c.confirmed > 0 && !p.state().handing_over
    })?;
    assert!(!pc.state().writer() && m.state().writer());
    drop(pc);
    drop(m);
    let s = md.open();
    let mut offline = Account::load(&s, Some((NAME, PASS)))?;
    trade(&mut offline, &s)?;
    // Use a snapshot larger than the 32 KiB remote-control frame limit.
    let mut st = offline.state.clone();
    for i in 0..2000 {
        st.image.prefs.stars.insert(format!("1:TEST{i}-USDT"));
    }
    st.image.revision += 1;
    offline.save(&s, st)?;
    drop(offline);
    let mut m = Device {
        a: Some(Account::load(&s, None)?),
        s,
        c: Channel::default(),
    };
    m.tick()?;
    sleep(Duration::from_millis(450));
    let s = pd.open();
    let mut pc = Device {
        a: Some(Account::load(&s, None)?),
        s,
        c: Channel::default(),
    };
    assert!(pc.state().image.book.positions.is_empty());
    wait_for(&mut pc, &mut m, |p, m| {
        p.state().image.revision == m.state().image.revision && m.c.confirmed > 0
    })?;
    let synced = Account::load(&pc.s, None)?;
    assert_eq!(
        serde_json::to_vec(&synced.state.image)?,
        serde_json::to_vec(&m.state().image)?
    );
    assert!(synced.state.image.book.free() < D::from(10_000));
    assert_eq!(synced.state.image.book.positions.len(), 1);
    assert_eq!(synced.state.image.book.pending.len(), 1);
    assert_eq!(synced.state.image.prefs.language, 1);
    let mut st = m.state().clone();
    st.transfer()?;
    m.a.as_mut().unwrap().save(&m.s, st)?;
    m.c.refresh();
    wait_for(&mut pc, &mut m, |p, m| {
        p.state().writer() && !m.state().handing_over
    })?;
    assert!(!m.state().writer());
    Ok(())
}

#[test]
fn interrupted_first_login_can_rescan_but_cannot_switch_identities() -> Result<()> {
    let pd = TestDir::new();
    let md = TestDir::new();
    let s = pd.open();
    let mut pc = Device {
        a: Some(desktop(&s)?),
        s,
        c: Channel::default(),
    };
    let mut m = Device {
        s: md.open(),
        a: None,
        c: Channel::default(),
    };
    let text = pc.c.host(pc.a.as_ref().unwrap(), PASS)?;
    m.c.join(&text, NAME.into(), Zeroizing::new(PASS.into()), false, None)?;
    wait_for(&mut pc, &mut m, |p, _| !p.c.candidate().is_empty())?;
    pc.c.approve(pc.a.as_ref().unwrap())?;
    // Only poll the phone. Simulate a desktop crash before processing Ready.
    let start = Instant::now();
    while m.a.is_none() {
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "phone did not persist"
        );
        m.tick()?;
        sleep(Duration::from_millis(20));
    }
    drop(pc);
    drop(m);
    sleep(Duration::from_millis(400));
    let load = |s| -> Result<Device> {
        Ok(Device {
            a: Some(Account::load(&s, Some((NAME, PASS)))?),
            s,
            c: Channel::default(),
        })
    };
    let mut pc = load(pd.open())?;
    let mut m = load(md.open())?;
    assert!(pc.state().writer() && m.state().pending() && !m.state().writer());
    assert!(Account::load(&m.s, None).is_err());
    let other = TestDir::new();
    let mut alien = Channel::default();
    let wrong = alien.host(&desktop(&other.open())?, PASS)?;
    assert!(m
        .c
        .join(
            &wrong,
            NAME.into(),
            Zeroizing::new(PASS.into()),
            false,
            m.a.as_ref()
        )
        .is_err());
    let fresh = pc.c.host(pc.a.as_ref().unwrap(), PASS)?;
    assert_ne!(fresh, text);
    // The phone will first try its saved reconnect key against the short-lived invite.
    wait_for(&mut pc, &mut m, |_, phone| {
        phone.c.status.contains("等待自动重连")
    })?;
    pc.tick()?;
    assert!(pc.c.pairing() && pc.c.candidate().is_empty());
    m.c.join(
        &fresh,
        NAME.into(),
        Zeroizing::new(PASS.into()),
        false,
        m.a.as_ref(),
    )?;
    wait_for(&mut pc, &mut m, |p, _| !p.c.candidate().is_empty())?;
    pc.c.approve(pc.a.as_ref().unwrap())?;
    wait_for(&mut pc, &mut m, |p, m| {
        m.c.confirmed > 0 && !p.state().handing_over
    })?;
    assert!(m.state().writer() && !pc.state().writer());
    Ok(())
}

#[test]
fn wss_rejects_wrong_password_before_claim() -> Result<()> {
    let pd = TestDir::new();
    let md = TestDir::new();
    let s = pd.open();
    let mut pc = Device {
        a: Some(desktop(&s)?),
        s,
        c: Channel::default(),
    };
    let mut m = Device {
        s: md.open(),
        a: None,
        c: Channel::default(),
    };
    let text = pc.c.host(pc.a.as_ref().unwrap(), PASS)?;
    m.c.join(
        &text,
        NAME.into(),
        Zeroizing::new("wrong-password".into()),
        true,
        None,
    )?;
    let start = Instant::now();
    while pc.tick().is_ok() && m.tick().is_ok() {
        assert!(pc.c.candidate().is_empty());
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "bad login not rejected"
        );
        sleep(Duration::from_millis(20));
    }
    assert!(pc.c.candidate().is_empty() && pc.state().writer() && !Account::exists(&m.s)?);
    assert!(pc.c.approve(pc.a.as_ref().unwrap()).is_err());
    Ok(())
}
