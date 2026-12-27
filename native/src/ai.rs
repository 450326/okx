//! Encrypted per-device profiles. No exchange keys or order data in this vault.
mod protocol;
use crate::store::Store;
use anyhow::{anyhow, ensure, Context, Result};
pub use protocol::request;
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use zeroize::{ZeroizeOnDrop, Zeroizing};

pub const LOCAL: usize = 9;
pub const PROVIDERS: [(&str, &str, &str); 10] = [
    ("OpenAI GPT", "https://api.openai.com/v1", "gpt-4.1-mini"),
    (
        "Claude",
        "https://api.anthropic.com/v1",
        "claude-sonnet-4-6",
    ),
    (
        "Gemini",
        "https://generativelanguage.googleapis.com/v1beta",
        "gemini-2.5-flash",
    ),
    ("xAI Grok", "https://api.x.ai/v1", "grok-4.3"),
    ("DeepSeek", "https://api.deepseek.com/v1", "deepseek-flash"),
    (
        "通义 Qwen",
        "https://dashscope.aliyuncs.com/compatible-mode/v1",
        "qwen-plus",
    ),
    ("Kimi", "https://api.moonshot.cn/v1", "kimi-k2.5"),
    (
        "智谱 GLM",
        "https://open.bigmodel.cn/api/paas/v4",
        "glm-4.7",
    ),
    ("MiniMax", "https://api.minimaxi.com/v1", "MiniMax-M2.5"),
    ("本机模型", "http://127.0.0.1:11434/v1", "qwen3:4b"),
];
pub const DEFAULT_PROMPT: &str =
    "请用中文分析趋势、量价变化、支撑阻力和风险，说明依据和不确定性，数据不足时明确指出。";
#[derive(Clone, Serialize, Deserialize, ZeroizeOnDrop)]
pub struct Profile {
    pub alias: String,
    pub provider: usize,
    pub base: String,
    pub name: String,
    pub key: String,
}
impl Profile {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.provider < PROVIDERS.len(), "请选择服务商");
        ensure!(
            !self.alias.trim().is_empty()
                && self.alias.chars().count() <= 32
                && !self.alias.contains(char::is_control),
            "别名需为 1 至 32 个字符"
        );
        ensure!(
            !self.name.is_empty()
                && self.name.len() <= 160
                && self
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_:/".contains(&b))
                && !self.name.contains(".."),
            "请填写有效的模型名称"
        );
        ensure!(
            (self.provider == LOCAL || !self.key.is_empty())
                && self.key.len() <= 2048
                && self.key.bytes().all(|b| b.is_ascii_graphic()),
            "请填写有效的模型 API Key"
        );
        let url = url::Url::parse(&self.base).map_err(|_| anyhow!("BaseURL 无效"))?;
        if self.provider == LOCAL {
            ensure!(
                matches!(url.host(), Some(url::Host::Ipv4(a)) if a.is_loopback())
                    || matches!(url.host(),Some(url::Host::Ipv6(a)) if a.is_loopback()),
                "本机模型只允许 127.0.0.1 或 [::1]"
            );
        }
        ensure!(
            self.base.len() <= 512
                && (url.scheme() == "https" || (self.provider == LOCAL && url.scheme() == "http"))
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
                && url.query().is_none()
                && !self.base.contains(['\\', '\r', '\n']),
            "BaseURL 只允许不含凭据、参数或片段的 HTTPS 地址"
        );
        Ok(())
    }
}

pub const WEEK: i64 = 7 * 24 * 60 * 60;
#[derive(Clone, Serialize, Deserialize)]
pub struct Grant {
    pub account: String,
    pub mode: i32,
    pub market: String,
    pub period: i32,
    pub alias: String,
    pub qty: rust_decimal::Decimal,
    pub gear: u32,
    pub tp: rust_decimal::Decimal,
    pub sl: rust_decimal::Decimal,
    pub share: bool,
    pub issued: i64,
    pub limit: u32,
    pub used: u32,
    pub interval: u32,
    pub last: i64,
}
impl Grant {
    pub fn remaining(&self, now: i64) -> Option<u64> {
        let age = now.checked_sub(self.issued)?;
        ((0..WEEK).contains(&age) && now >= self.last && self.used < self.limit)
            .then(|| (WEEK - age) as u64)
    }
}
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Profiles {
    #[serde(default)]
    pub grants: Vec<Grant>,
    pub entries: Vec<Profile>,
    pub active: Option<usize>,
    pub prompt: String,
}
impl Profiles {
    pub fn current(&self) -> Result<&Profile> {
        self.active
            .and_then(|i| self.entries.get(i))
            .context("请先启用模型")
    }
    pub fn save(&mut self, i: Option<usize>, entry: Profile) -> Result<()> {
        entry.validate()?;
        ensure!(
            !self
                .entries
                .iter()
                .enumerate()
                .any(|(j, e)| Some(j) != i && e.alias == entry.alias),
            "别名已使用"
        );
        if let Some(i) = i {
            let old = self.entries.get_mut(i).context("配置不存在")?;
            self.grants.retain(|g| g.alias != old.alias);
            *old = entry;
        } else {
            ensure!(self.entries.len() < 32, "最多保存 32 条配置");
            self.entries.push(entry);
            if self.entries.len() == 1 {
                self.active = Some(0);
            }
        }
        Ok(())
    }
    pub fn remove(&mut self, i: usize) -> Result<()> {
        ensure!(i < self.entries.len(), "配置不存在");
        self.grants.retain(|g| g.alias != self.entries[i].alias);
        self.entries.remove(i);
        self.active = self
            .active
            .filter(|a| *a != i)
            .map(|a| if a > i { a - 1 } else { a });
        Ok(())
    }
}

const VAULT: &str = "ai-vault-v1";
#[derive(Serialize, Deserialize)]
struct Sealed {
    salt: [u8; 16],
    nonce: [u8; 12],
    ciphertext: Vec<u8>,
}
pub struct Vault {
    key: Zeroizing<[u8; 32]>,
    salt: [u8; 16],
    pub profiles: Profiles,
    sealed: Option<String>,
}
fn random<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0; N];
    SystemRandom::new()
        .fill(&mut buf)
        .map_err(|_| anyhow!("无法生成随机数"))?;
    Ok(buf)
}
pub(crate) fn derive(pass: &str, salt: &[u8; 16]) -> Result<Zeroizing<[u8; 32]>> {
    ensure!(
        (8..=256).contains(&pass.chars().count()) && !pass.trim().is_empty(),
        "本机授权密码为 8 至 256 个字符"
    );
    let mut key = Zeroizing::new([0; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        std::num::NonZeroU32::new(600_000).unwrap(),
        salt,
        pass.as_bytes(),
        key.as_mut(),
    );
    Ok(key)
}
pub(crate) fn cipher(key: &[u8]) -> Result<aead::LessSafeKey> {
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, key).map_err(|_| anyhow!("无法初始化加密"))?,
    ))
}
impl Vault {
    pub fn exists(store: &Store) -> Result<bool> {
        Ok(store.get::<Sealed>(VAULT)?.is_some())
    }
    pub fn unlock(store: &Store, pass: &str, create: bool) -> Result<Self> {
        if let Some(mut v) = store.get::<Sealed>(VAULT)? {
            ensure!(!create, "密码已设置，请解锁");
            let sealed = Some(serde_json::to_string(&v)?);
            let key = derive(pass, &v.salt)?;
            let mut buf = Zeroizing::new(std::mem::take(&mut v.ciphertext));
            let raw = cipher(key.as_ref())?
                .open_in_place(
                    aead::Nonce::assume_unique_for_key(v.nonce),
                    aead::Aad::from(VAULT.as_bytes()),
                    buf.as_mut_slice(),
                )
                .map_err(|_| anyhow!("授权密码错误或配置已损坏"))?;
            let profiles: Profiles =
                serde_json::from_slice(raw).map_err(|_| anyhow!("配置格式异常"))?;
            for p in &profiles.entries {
                p.validate()?;
            }
            Ok(Self {
                key,
                salt: v.salt,
                sealed,
                profiles,
            })
        } else {
            ensure!(create, "请先创建授权密码");
            let salt = random()?;
            let mut v = Self {
                key: derive(pass, &salt)?,
                salt,
                profiles: Profiles::default(),
                sealed: None,
            };
            v.commit(
                store,
                Profiles {
                    prompt: DEFAULT_PROMPT.into(),
                    ..Default::default()
                },
            )?;
            Ok(v)
        }
    }
    pub fn verify(&self, pass: &str) -> Result<()> {
        use hmac::{Hmac, Mac};
        // Verify the re-entered password against the already unlocked key, never create a new vault here.
        let proof = |key: &[u8]| {
            let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key)
                .map_err(|_| anyhow!("无法初始化校验密钥"))?;
            mac.update(b"okx-native/ai-authorize-v1");
            Ok::<_, anyhow::Error>(mac)
        };
        proof(derive(pass, &self.salt)?.as_ref())?
            .verify(&proof(self.key.as_ref())?.finalize().into_bytes())
            .map_err(|_| anyhow!("授权密码错误，未开启自动交易"))
    }
    pub fn commit(&mut self, store: &Store, next: Profiles) -> Result<()> {
        let nonce = random()?;
        let mut ciphertext = Zeroizing::new(serde_json::to_vec(&next)?);
        cipher(self.key.as_ref())?
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(VAULT.as_bytes()),
                &mut *ciphertext,
            )
            .map_err(|_| anyhow!("模型配置加密失败"))?;
        let sealed = serde_json::to_string(&Sealed {
            nonce,
            salt: self.salt,
            ciphertext: std::mem::take(&mut *ciphertext),
        })?;
        store.compare_set(VAULT, self.sealed.as_deref(), &sealed)?;
        self.sealed = Some(sealed);
        self.profiles = next;
        Ok(())
    }
}

// A deterministic, on-device summary. It never enters the model or order pipeline.
pub fn local_summary(bars: &[crate::market::Bar], period: &str) -> Result<String> {
    ensure!(bars.len() >= 20, "本地 K 线不足 20 根，请等待行情更新");
    let recent = &bars[bars.len() - 20..];
    let price = recent[19].close;
    let fast = recent[15..].iter().map(|b| b.close).sum::<f64>() / 5.;
    let slow = recent.iter().map(|b| b.close).sum::<f64>() / 20.;
    let high = recent
        .iter()
        .map(|b| b.high)
        .fold(f64::NEG_INFINITY, f64::max);
    let low = recent.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let avg = recent[..19].iter().map(|b| b.volume).sum::<f64>() / 19.;
    ensure!(
        [price, fast, slow, low, high]
            .iter()
            .all(|v| v.is_finite() && *v > 0.),
        "K 线数据无效"
    );
    let trend = if price > fast && fast > slow {
        "现价高于两条均线，短期偏强"
    } else if price < fast && fast < slow {
        "现价低于两条均线，短期偏弱"
    } else {
        "价格和均线方向不一致，趋势尚未确认"
    };
    let vol = if avg > 0. {
        format!(
            "最新一根成交量为此前 19 根均量的 {:.2} 倍。",
            recent[19].volume / avg
        )
    } else {
        "成交量数据不足。".into()
    };
    let fmt = |v: f64| {
        format!("{v:.10}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    Ok(format!("本地统计 · {} · {}\n{}。\nMA5 {}   MA20 {}\n近 20 根区间 {} – {}，振幅 {:.2}%。\n{}最新 K 线可能尚未收盘。\n仅使用设备内行情数据，无模型调用，不触发交易。",
        period,crate::time_label(recent[19].ts),trend,fmt(fast),fmt(slow),fmt(low),fmt(high),(high/low-1.)*100.,vol))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vault_rejects_tampering_stale_windows_and_wrong_passwords() {
        let dir = std::env::temp_dir().join(format!(
            "okx-ai-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        {
            let db = Store::open(&dir).unwrap();
            let mut vault = Vault::unlock(&db, "safe-test-fixture", true).unwrap();
            let mut second = Vault::unlock(&db, "safe-test-fixture", false).unwrap();
            let mut profiles = vault.profiles.clone();
            let profile = Profile {
                alias: "test".into(),
                base: PROVIDERS[0].1.into(),
                key: "not-a-real-model-key".into(),
                name: "unit-model".into(),
                provider: 0,
            };
            profiles.save(None, profile.clone()).unwrap();
            assert!(profiles.save(None, profile).is_err());
            vault.commit(&db, profiles).unwrap();
            assert!(second.commit(&db, Profiles::default()).is_err());
            assert!(Vault::unlock(&db, "wrong-secret", false).is_err());
            assert_eq!(
                Vault::unlock(&db, "safe-test-fixture", false)
                    .unwrap()
                    .profiles
                    .current()
                    .unwrap()
                    .key,
                "not-a-real-model-key"
            );
            let mut sealed = db.get::<Sealed>(VAULT).unwrap().unwrap();
            assert!(!serde_json::to_string(&sealed)
                .unwrap()
                .contains("not-a-real-model-key"));
            sealed.ciphertext[0] ^= 1;
            db.set(VAULT, &sealed).unwrap();
            assert!(Vault::unlock(&db, "safe-test-fixture", false).is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
