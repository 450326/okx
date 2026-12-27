//! One encrypted Solana signing key per installation. The backup carries only
//! the versioned envelope. There is no unlocked session or generic signing API.
use super::{key, swap::Quote};
use crate::store::Store;
use anyhow::{anyhow, ensure, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair},
};
use zeroize::Zeroizing;

const KEY: &str = "chain-vault-v1";
const PREFIX: &str = "OKXW1-";
const INVALID: &str = "加密钱包备份无效";
const DENIED: &str = "钱包密码错误或备份损坏";
const HEADER: usize = 32 + 16 + 12;
const LEN: usize = HEADER + 32 + 16;

#[derive(Clone)]
pub struct Vault {
    data: [u8; LEN],
}
pub(super) fn validate_password(password: &str) -> Result<()> {
    ensure!(
        password.trim().chars().count() >= 12,
        "钱包密码至少 12 个字符"
    );
    ensure!(password.len() <= 256, "钱包密码过长");
    Ok(())
}

pub(super) fn derived(pass: &str, salt: &[u8]) -> Result<LessSafeKey> {
    ensure!(!pass.is_empty() && pass.len() <= 256, DENIED);
    let params = Params::new(32768, 3, 1, Some(32)).map_err(|_| anyhow!("钱包配置错误"))?;
    let mut buf = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pass.as_bytes(), salt, buf.as_mut())
        .map_err(|_| anyhow!("钱包解锁失败"))?;
    Ok(LessSafeKey::new(
        UnboundKey::new(&aead::AES_256_GCM, buf.as_ref()).map_err(|_| anyhow!(DENIED))?,
    ))
}
fn nonce(header: &[u8]) -> Nonce {
    Nonce::assume_unique_for_key(header[48..60].try_into().unwrap())
}
fn aad(header: &[u8]) -> Aad<Vec<u8>> {
    Aad::from([PREFIX.as_bytes(), header].concat())
}
impl Vault {
    pub fn load(store: &Store) -> Result<Option<Self>> {
        store
            .get::<String>(KEY)?
            .map(|s| Self::decode(&s))
            .transpose()
    }
    pub fn install(&self, store: &Store) -> Result<()> {
        // Never overwrite an existing wallet, even with a concurrent app window.
        store
            .compare_set(KEY, None, &serde_json::to_string(&self.encode())?)
            .context("已有钱包或存储失败，未覆盖")
    }
    pub fn create(password: &str) -> Result<Self> {
        validate_password(password)?;
        let mut data = [0u8; LEN];
        let mut seed = Zeroizing::new([0u8; 32]);
        let rng = SystemRandom::new();
        rng.fill(seed.as_mut())
            .and_then(|_| rng.fill(&mut data[32..HEADER]))
            .map_err(|_| anyhow!("无法生成钱包"))?;
        let pair = Ed25519KeyPair::from_seed_unchecked(seed.as_ref())
            .map_err(|_| anyhow!("无法生成钱包"))?;
        data[..32].copy_from_slice(pair.public_key().as_ref());
        let header = &data[..HEADER];
        let tag = derived(password, &header[32..48])?
            .seal_in_place_separate_tag(nonce(header), aad(header), seed.as_mut())
            .map_err(|_| anyhow!("无法加密钱包"))?;
        data[HEADER..HEADER + 32].copy_from_slice(seed.as_ref());
        data[HEADER + 32..].copy_from_slice(tag.as_ref());
        Ok(Self { data })
    }
    fn decode(text: &str) -> Result<Self> {
        let raw = text.trim().strip_prefix(PREFIX).context(INVALID)?;
        ensure!(raw.len() == 144, INVALID);
        let mut data = [0; LEN];
        ensure!(
            URL_SAFE_NO_PAD.decode_slice(raw, &mut data).ok() == Some(LEN),
            INVALID
        );
        let v = Self { data };
        key(&v.owner())?;
        Ok(v)
    }
    fn encode(&self) -> String {
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(self.data))
    }
    pub fn owner(&self) -> String {
        bs58::encode(&self.data[..32]).into_string()
    }
    fn unlock(&self, password: &str) -> Result<Ed25519KeyPair> {
        let header = &self.data[..HEADER];
        let mut encrypted = Zeroizing::new(self.data[HEADER..].to_vec());
        let seed = derived(password, &header[32..48])?
            .open_in_place(nonce(header), aad(header), &mut encrypted)
            .map_err(|_| anyhow!(DENIED))?;
        let pair = Ed25519KeyPair::from_seed_unchecked(seed).map_err(|_| anyhow!(DENIED))?;
        ensure!(pair.public_key().as_ref() == &header[..32], DENIED);
        Ok(pair)
    }
    pub fn restore(text: &str, password: &str) -> Result<Self> {
        let vault = Self::decode(text)?;
        vault.unlock(password)?;
        Ok(vault)
    }
    pub fn backup(&self, password: &str) -> Result<String> {
        self.unlock(password)?;
        Ok(self.encode())
    }
    pub fn sign(&self, password: &str, q: &Quote) -> Result<Vec<u8>> {
        ensure!(
            q.intent.owner == self.owner()
                && q.sol_debit.is_some()
                && q.tx.len() > 65
                && q.tx[0] == 1
                && q.tx[1..65] == [0; 64]
                && q.seconds() > 2,
            "请核对账户并重新报价"
        );
        let pair = self.unlock(password)?;
        ensure!(q.seconds() > 1, "报价已过期，请重新报价");
        let mut bytes = q.tx.clone();
        let sig = pair.sign(&bytes[65..]);
        bytes[1..65].copy_from_slice(sig.as_ref());
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PASS: &str = "fixture passphrase for offline test only";
    #[test]
    fn wallet_backup_roundtrip_and_integrity() {
        assert!(Vault::create("short").is_err());
        let wallet = Vault::create(PASS).unwrap();
        let mut quote = Quote {
            intent: crate::chain::swap::Intent {
                input: crate::chain::USDC.into(),
                output: crate::chain::SOL.into(),
                pay: 10,
                scale: rust_decimal::Decimal::ONE,
                owner: wallet.owner(),
            },
            receive: 11,
            minimum: 10,
            impact: None,
            tx: {
                let mut tx = vec![0; 65];
                tx[0] = 1;
                tx.extend_from_slice(b"offline signature fixture");
                tx
            },
            sol_debit: None,
            at: std::time::Instant::now(),
        };
        assert!(wallet.sign(PASS, &quote).is_err());
        quote.sol_debit = Some(5000);
        quote.intent.owner = crate::chain::SOL.into();
        assert!(wallet.sign(PASS, &quote).is_err());
        quote.intent.owner = wallet.owner();
        assert!(wallet.sign("incorrect", &quote).is_err());
        quote.at = std::time::Instant::now();
        let mut bytes = wallet.sign(PASS, &quote).unwrap();
        assert!(quote.verify(bytes.clone()).is_ok());
        *bytes.last_mut().unwrap() ^= 1;
        assert!(quote.verify(bytes).is_err());
        quote.at -= std::time::Duration::from_secs(300);
        assert!(wallet.sign(PASS, &quote).is_err());
        let blob = wallet.backup(PASS).unwrap();
        assert!(!blob.contains(PASS));
        assert_eq!(Vault::restore(&blob, PASS).unwrap().owner(), wallet.owner());
        assert!(Vault::restore(&blob, "wrong").is_err());
        assert!(Vault::restore("not a backup", PASS).is_err());
        let mut bad = wallet.clone();
        bad.data[0] ^= 1;
        assert!(bad.backup(PASS).is_err());
        let mut bad = wallet.clone();
        bad.data[HEADER] ^= 1;
        assert!(bad.backup(PASS).is_err());
        let dir =
            std::env::temp_dir().join(format!("wallet-{}", chrono::Utc::now().timestamp_micros()));
        {
            let db = Store::open(&dir).unwrap();
            wallet.install(&db).unwrap();
            assert!(bad.install(&db).is_err());
            assert_eq!(Vault::load(&db).unwrap().unwrap().owner(), wallet.owner());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
