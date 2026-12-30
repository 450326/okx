//! One personal simulation account per installation, isolated from the guest ledger.
//! Both the login verifier and the local account data are authenticated ciphertext.
//! Only a device-specific random login ticket may be remembered outside SQLite.
use super::*;
use crate::{
    ai::{cipher, derive},
    store::Store,
};
use ring::aead::{Aad, Nonce};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
};
use zeroize::Zeroizing;

pub(super) const ROW: &str = "personal-v1";
pub(super) const MAX: usize = 8 * 1024 * 1024;
const WRONG: &str = "本地账号或密码错误";
const AAD: &[u8] = b"okx-native/personal/account-v1";
#[derive(Serialize, Deserialize, Clone)]
struct Sealed {
    nonce: [u8; 12],
    data: String,
}
impl Sealed {
    fn seal(key: &[u8], plain: &[u8]) -> Result<Self> {
        let nonce = link::random()?;
        let mut data = Zeroizing::new(plain.to_vec());
        cipher(key)?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(AAD),
                &mut *data,
            )
            .map_err(|_| anyhow::anyhow!("账号保存失败"))?;
        Ok(Self {
            nonce,
            data: B64.encode(&*data),
        })
    }
    fn open(&self, key: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let mut bytes = Zeroizing::new(B64.decode(&self.data)?);
        let n = cipher(key)?
            .open_in_place(
                Nonce::assume_unique_for_key(self.nonce),
                Aad::from(AAD),
                &mut bytes,
            )
            .map_err(|_| anyhow::anyhow!(WRONG))?
            .len();
        bytes.truncate(n);
        Ok(bytes)
    }
}
#[derive(Serialize, Deserialize, Clone)]
struct Login {
    name: String,
    salt: [u8; 16],
    wrapped: Sealed,
}
#[derive(Serialize, Deserialize)]
struct Record {
    login: Login,
    sealed: Sealed,
}

pub(super) fn password_key(
    name: &str,
    pass: &str,
    salt: &[u8; 16],
    purpose: &[u8],
) -> Result<Zeroizing<[u8; 32]>> {
    ensure!(
        (1..=36).contains(&name.chars().count())
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || "_-.".contains(c)),
        "账号限 1–36 个字母、汉字、数字或 _ - ."
    );
    ensure!(
        (8..=256).contains(&pass.chars().count()) && !pass.trim().is_empty(),
        "账号密码为 8 至 256 个字符"
    );
    let digest = Sha256::new()
        .chain_update(AAD)
        .chain_update(purpose)
        .chain_update(salt)
        .chain_update(name.as_bytes())
        .finalize();
    derive(pass, digest[..16].try_into()?)
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Preferences {
    pub stars: std::collections::BTreeSet<String>,
    pub indicators: Indicators,
    pub language: i32,
    pub light: bool,
    pub currency: i32,
    pub units: [i32; 5],
}
impl Preferences {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.indicators.valid()
                && (0..4).contains(&self.language)
                && (0..3).contains(&self.currency)
                && self.stars.len() <= 25000
                && self.stars.iter().all(|s| s.len() <= 256)
                && self
                    .units
                    .iter()
                    .enumerate()
                    .all(|(source, unit)| ticket::supports_unit(source as i32, *unit)),
            "同步设置无效"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Image {
    pub id: String,
    pub turn: u64,
    pub revision: u64,
    pub book: Book,
    pub prefs: Preferences,
}
impl Image {
    pub fn validate(&self) -> Result<()> {
        Store::check_book(&self.book)?;
        self.prefs.validate()?;
        let max = D::from(1_000_000_000u64);
        let valid = |v: D| v > D::ZERO && v <= max;
        let mut ids = HashSet::new();
        let market = |s: &str| {
            s.len() <= 256
                && (crate::book::share::quote_key(s).is_some()
                    || s.split_once(':').is_some_and(|(s, v)| {
                        matches!(s, "0" | "1" | "2" | "3" | "4") && !v.is_empty()
                    }))
        };
        let order_valid = |o: &Order| {
            market(&o.market)
                && (!o.market.starts_with("5:")
                    || crate::book::share::valid_order(o)
                    || crate::book::share::valid_contract(o))
                && valid(o.qty)
                && o.id != 0
                && o.tp.is_none_or(valid)
                && o.sl.is_none_or(valid)
        };
        let max_value = D::from(1_000_000_000_000_000_000_i64) * D::from(10000);
        let bounded = |v: D| v.abs() <= max_value;
        ensure!(
            self.id.len() == 22
                && B64.decode(&self.id).is_ok_and(|v| v.len() == 16)
                && self.revision < u64::MAX
                && self.turn <= self.revision
                && [self.book.balance, self.book.realized, self.book.fees]
                    .into_iter()
                    .all(bounded)
                && self.book.positions.iter().all(|p| order_valid(&p.order)
                    && ids.insert(p.order.id)
                    && valid(p.entry)
                    && valid(p.mark)
                    && bounded(p.margin))
                && self
                    .book
                    .pending
                    .iter()
                    .all(|o| order_valid(o) && ids.insert(o.id))
                && self.book.equity_samples.iter().all(|(_, v)| bounded(*v))
                && self.book.history.iter().all(|r| (market(&r.market)
                    || ((r.market == "USDT" || crate::derivatives::valid_record(&r.market))
                        && r.receipt.is_none()
                        && r.id > 0
                        && r.id <= self.book.sequence))
                    && r.note.len() <= 4096
                    && bounded(r.balance)
                    && bounded(r.change)
                    && r.receipt.as_ref().is_none_or(|v| v.order.id == r.id
                        && v.order.market == r.market
                        && order_valid(&v.order)
                        && v.price.is_none_or(valid)
                        && v.entry.is_none_or(valid)
                        && bounded(v.fee)
                        && bounded(v.margin))),
            "同步账本校验失败"
        );
        Ok(())
    }
}

// Private device credentials, local role and acknowledgements never go into Image.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Access {
    pub device: String,
    pub key: [u8; 16],
    pub pin: [u8; 32],
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct State {
    pub image: Image,
    pub address: SocketAddrV4,
    pub private: Option<Vec<u8>>,
    pub access: Option<Access>,
    pub handing_over: bool,
    pub last_sync: i64,
    pub paused: bool,
}
impl State {
    pub fn address_field(&self) -> String {
        if self.address.ip().is_loopback() {
            String::new()
        } else {
            self.address.to_string()
        }
    }
    pub fn pending(&self) -> bool {
        !self.host() && self.image.revision == 0
    }
    pub fn host(&self) -> bool {
        self.private.is_some()
    }
    pub fn writer(&self) -> bool {
        self.host() == self.image.turn.is_multiple_of(2)
    }
    pub fn transfer(&mut self) -> Result<()> {
        ensure!(
            self.writer() && self.access.is_some() && !self.handing_over,
            "当前设备没有交易权"
        );
        self.image.turn = self.image.turn.checked_add(1).context("同步次数已达上限")?;
        self.image.revision = self
            .image
            .revision
            .checked_add(1)
            .context("同步次数已达上限")?;
        self.handing_over = true;
        Ok(())
    }
}

pub(super) struct Account {
    login: Login,
    key: Zeroizing<[u8; 32]>,
    saved: String,
    pub state: State,
}
impl Account {
    pub fn name(&self) -> &str {
        &self.login.name
    }
    pub fn exists(s: &Store) -> Result<bool> {
        Ok(s.get::<Record>(ROW)?.is_some())
    }
    pub fn create(s: &Store, name: String, pass: &str, state: State) -> Result<Self> {
        ensure!(!Self::exists(s)?, "本机已有账号，请先登录");
        let salt = link::random()?;
        let wrap = password_key(&name, pass, &salt, b"login")?;
        let key = Zeroizing::new(link::random::<32>()?);
        let login = Login {
            name,
            salt,
            wrapped: Sealed::seal(&*wrap, &*key)?,
        };
        let mut a = Self {
            login,
            key,
            saved: String::new(),
            state,
        };
        a.save(s, a.state.clone())?;
        Ok(a)
    }
    pub fn load(s: &Store, login: Option<(&str, &str)>) -> Result<Self> {
        let row = s.get::<Record>(ROW)?.context("尚未注册本地账号")?;
        let saved = serde_json::to_string(&row)?;
        let raw = if let Some((name, pass)) = login {
            let wrap = password_key(name, pass, &row.login.salt, b"login")?;
            ensure!(name == row.login.name, WRONG);
            row.login.wrapped.open(&*wrap)?
        } else {
            Zeroizing::new(fs::read(s.login_file()).context("请重新登录本地账号")?)
        };
        let key = Zeroizing::new(<[u8; 32]>::try_from(raw.as_slice()).context(WRONG)?);
        let state: State = serde_json::from_slice(&row.sealed.open(&*key)?)?;
        state.image.validate()?;
        link::address(&state.address.to_string())?;
        Ok(Self {
            login: row.login,
            key,
            state,
            saved,
        })
    }

    // An explicit "remember me" ticket is device-local. Do not put it in a DB snapshot.
    pub fn remember(&self, s: &Store) -> Result<()> {
        Self::forget(s)?;
        let mut open = OpenOptions::new();
        open.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.mode(0o600);
        }
        let mut f = open.open(s.login_file())?;
        f.write_all(&*self.key)?;
        f.sync_all()?;
        Ok(())
    }
    pub fn forget(s: &Store) -> Result<()> {
        match fs::remove_file(s.login_file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
    pub fn save(&mut self, s: &Store, next: State) -> Result<()> {
        next.image.validate()?;
        let raw = Zeroizing::new(serde_json::to_vec(&next)?);
        ensure!(raw.len() <= MAX, "同步账本超过 8 MiB，已停止写入");
        let sealed = Sealed::seal(&*self.key, &raw)?;
        let saved = serde_json::to_string(&Record {
            login: self.login.clone(),
            sealed,
        })?;
        s.compare_set(ROW, (!self.saved.is_empty()).then_some(&self.saved), &saved)
            .context("账号已在其他窗口变更，请重新登录")?;
        self.saved = saved;
        self.state = next;
        Ok(())
    }
    pub fn update(&mut self, s: &Store, book: &Book, prefs: &Preferences) -> Result<()> {
        ensure!(self.state.writer(), READ_ONLY);
        let mut next = self.state.clone();
        next.image.revision = next
            .image
            .revision
            .checked_add(1)
            .context("同步次数已达上限")?;
        next.image.book = book.clone();
        next.image.prefs = prefs.clone();
        self.save(s, next)
    }
    pub fn accept(&mut self, s: &Store, image: Image) -> Result<bool> {
        let st = &self.state;
        let old = &st.image;
        ensure!(image.id == old.id, "同步账号不匹配");
        if image.revision <= old.revision {
            ensure!(image.turn <= old.turn, "交易权版本冲突");
            return Ok(false);
        }
        // Only a mirror can accept a newer snapshot. Exactly one turn advance
        // grants ownership. Lost ACKs replay the same image, never a trade.
        ensure!(
            !st.writer() && (image.turn == old.turn || image.turn == old.turn + 1),
            "交易权版本冲突"
        );
        let mut next = st.clone();
        next.handing_over = false;
        next.image = image;
        next.last_sync = crate::book::now();
        self.save(s, next)?;
        Ok(true)
    }
    pub fn ack(&mut self, s: &Store, turn: u64, rev: u64) -> Result<()> {
        let st = &self.state;
        if st.image.turn == turn && st.image.revision == rev && st.handing_over {
            let mut next = st.clone();
            next.handing_over = false;
            next.last_sync = crate::book::now();
            self.save(s, next)?;
        }
        Ok(())
    }
}
