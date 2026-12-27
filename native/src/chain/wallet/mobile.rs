//! Phantom universal links. App redirects are single-use and scoped to the live request.
use super::Reply;
use anyhow::{anyhow, bail, ensure, Context, Result};
use crypto_box::{
    aead::{Aead, AeadCore, OsRng},
    PublicKey, SalsaBox, SecretKey,
};
use serde_json::{json, Value};
use url::Url;
use zeroize::Zeroizing;

#[derive(Default)]
pub(super) struct Client {
    private: Option<SecretKey>,
    shared: Option<SalsaBox>,
    session: Zeroizing<String>,
    redirect: String,
}

fn decode(s: &str) -> Result<Vec<u8>> {
    ensure!(s.len() <= 8192, "钱包响应过长");
    bs58::decode(s).into_vec().context("钱包响应无效")
}
fn encode(data: impl AsRef<[u8]>) -> String {
    bs58::encode(data).into_string()
}

impl Client {
    pub fn cancel(&mut self) {
        self.redirect.clear();
    }
    pub fn begin(&mut self, _owner: &str, tx: &[u8]) -> Result<()> {
        let _ = take();
        let url = self.link(tx)?;
        crate::news::platform::open(url.as_str())
    }
    fn link(&mut self, tx: &[u8]) -> Result<Url> {
        let method = if tx.is_empty() {
            *self = Self::default();
            self.private = Some(SecretKey::generate(&mut OsRng));
            "connect"
        } else {
            "signTransaction"
        };
        let secret = self.private.as_ref().context("请重新连接钱包")?;
        let nonce = SalsaBox::generate_nonce(&mut OsRng);
        self.redirect = format!(
            "okxaiagent://wallet/{}",
            encode(SalsaBox::generate_nonce(&mut OsRng))
        );
        let mut url = Url::parse(&format!("https://phantom.com/ul/v1/{method}"))?;
        url.query_pairs_mut()
            .append_pair(
                "dapp_encryption_public_key",
                &encode(secret.public_key().as_bytes()),
            )
            .append_pair("redirect_link", &self.redirect);
        if tx.is_empty() {
            url.query_pairs_mut()
                .append_pair("cluster", "mainnet-beta")
                .append_pair("app_url", "https://github.com/450326/okx");
        } else {
            let payload = Zeroizing::new(serde_json::to_vec(
                &json!({"session":self.session.as_str(),"transaction":encode(tx)}),
            )?);
            let data = self
                .shared
                .as_ref()
                .context("请重新连接钱包")?
                .encrypt(&nonce, payload.as_slice())
                .map_err(|_| anyhow!("钱包请求加密失败"))?;
            url.query_pairs_mut()
                .append_pair("nonce", &encode(nonce))
                .append_pair("payload", &encode(data));
        }
        ensure!(url.as_str().len() < 8192, "钱包请求过长");
        Ok(url)
    }
    pub fn poll(&mut self, signing: bool) -> Option<Result<Reply>> {
        let s = take()?;
        if self.redirect.is_empty() || s.split_once('?')?.0 != self.redirect {
            return None;
        }
        Some(self.receive(signing, &s))
    }
    fn receive(&mut self, signing: bool, s: &str) -> Result<Reply> {
        ensure!(
            !self.redirect.is_empty()
                && s.len() < 12288
                && s.split_once('?').is_some_and(|p| p.0 == self.redirect),
            "钱包请求已失效"
        );
        self.cancel();
        let url = Url::parse(s)?;
        let field = |name: &str| -> Result<String> {
            let mut values = url.query_pairs().filter(|(key, _)| key == name);
            let value = values.next().context("钱包响应不完整")?.1;
            ensure!(values.next().is_none(), "钱包响应无效");
            Ok(value.into_owned())
        };
        if field("errorCode").is_ok() {
            bail!("钱包已取消或拒绝请求")
        }
        let nonce: [u8; 24] = decode(&field("nonce")?)?
            .try_into()
            .map_err(|_| anyhow!("钱包响应无效"))?;
        if !signing {
            let peer =
                PublicKey::from(super::super::key(&field("phantom_encryption_public_key")?)?);
            self.shared = Some(SalsaBox::new(
                &peer,
                self.private.as_ref().context("请重新连接钱包")?,
            ));
        }
        let raw = Zeroizing::new(
            self.shared
                .as_ref()
                .context("请重新连接钱包")?
                .decrypt(&nonce.into(), decode(&field("data")?)?.as_slice())
                .map_err(|_| anyhow!("钱包响应校验失败"))?,
        );
        let data: Value = serde_json::from_slice(&raw).context("钱包响应无效")?;
        if signing {
            Ok(Reply::Signed(decode(
                data["transaction"].as_str().context("钱包未签名")?,
            )?))
        } else {
            let owner = data["public_key"].as_str().context("缺少钱包地址")?;
            super::super::key(owner)?;
            self.session = Zeroizing::new(
                data["session"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 2048)
                    .context("钱包会话无效")?
                    .to_owned(),
            );
            Ok(Reply::Connected(owner.to_owned()))
        }
    }
}
#[cfg(target_os = "android")]
fn take() -> Option<String> {
    use jni::{objects::JString, JavaVM};
    let vm = unsafe { JavaVM::from_raw(ndk_context::android_context().vm().cast()).ok()? };
    let mut env = vm.attach_current_thread().ok()?;
    let activity = crate::activity().ok()?;
    let r: jni::errors::Result<Option<String>> = env.with_local_frame(4, |env| {
        let value = env
            .call_method(
                activity.as_obj(),
                "takeWalletResponse",
                "()Ljava/lang/String;",
                &[],
            )?
            .l()?;
        if value.is_null() {
            return Ok(None);
        }
        let value = JString::from(value);
        let text: String = env.get_string(&value)?.into();
        Ok(Some(text))
    });
    if r.is_err() {
        let _ = env.exception_clear();
    }
    r.ok().flatten()
}
#[cfg(target_os = "ios")]
fn take() -> Option<String> {
    extern "C" {
        fn okx_wallet_take(dst: *mut u8, max: i32) -> i32;
    }
    let mut data = vec![0; 12288];
    let n = unsafe { okx_wallet_take(data.as_mut_ptr(), data.len() as i32) };
    if n <= 0 {
        return None;
    }
    data.truncate(n as usize);
    String::from_utf8(data).ok()
}
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn take() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phantom_encrypted_callback_bound_to_request() {
        let mut client = Client::default();
        let url = client.link(&[]).unwrap();
        let phantom = SecretKey::generate(&mut OsRng);
        let public = client.private.as_ref().unwrap().public_key();
        let shared = SalsaBox::new(&public, &phantom);
        let answer = |redirect: &str, data: Value| {
            let nonce = SalsaBox::generate_nonce(&mut OsRng);
            let bytes = shared.encrypt(&nonce, data.to_string().as_bytes()).unwrap();
            format!(
                "{redirect}?phantom_encryption_public_key={}&nonce={}&data={}",
                encode(phantom.public_key().as_bytes()),
                encode(nonce),
                encode(bytes)
            )
        };
        assert_eq!(url.host_str(), Some("phantom.com"));
        let response = answer(
            &client.redirect,
            json!({"session":"opaque","public_key":crate::chain::SOL}),
        );
        assert!(client
            .receive(false, &response.replace("wallet/", "other/"))
            .is_err());
        assert!(matches!(
            client.receive(false, &response).unwrap(),
            Reply::Connected(_)
        ));
        assert!(client.receive(false, &response).is_err());
        let link = client.link(&[20; 900]).unwrap();
        assert!(link.path().ends_with("/signTransaction") && !link.as_str().contains("opaque"));
        let signed = answer(&client.redirect, json!({"transaction":encode([21;900])}));
        assert!(
            matches!(client.receive(true,&signed).unwrap(),Reply::Signed(v) if v==vec![21;900])
        );
    }
}
