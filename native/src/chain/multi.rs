//! A portable account for receiving on multiple networks. Only public addresses
//! leave this module, except during an explicit, password-verified backup.
use super::networks::{Entry, Network, NETWORKS, TESTNETS};
use crate::store::Store;
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use bip39::Mnemonic;
use bitcoin::{
    bip32::{DerivationPath, Xpriv},
    hashes::{hash160, Hash},
    secp256k1::{PublicKey, Secp256k1},
    NetworkKind,
};
use ed25519_dalek_bip32::ExtendedSigningKey;
use ring::{
    aead::{Aad, Nonce},
    rand::{SecureRandom, SystemRandom},
};
use sha3::{Digest, Keccak256};
use zeroize::Zeroizing;

const PREFIX: &str = "OKXM1-";
const INVALID: &str = "加密钱包备份无效";
const DENIED: &str = "钱包密码错误或备份损坏";
// network class | salt | nonce | encrypted 128-bit entropy | authentication tag
const HEADER: usize = 1 + 16 + 12;
const LEN: usize = HEADER + 16 + 16;
const EVM: &str = "m/44'/60'/0'/0/0";
const TRON: &str = "m/44'/195'/0'/0/0";
const SOL: &str = "m/44'/501'/0'/0'";

fn key(test: bool) -> &'static str {
    if test {
        "multichain-test-v1"
    } else {
        "multichain-main-v1"
    }
}
pub(crate) fn saved(store: &Store, test: bool) -> Result<Option<String>> {
    store.get::<String>(key(test))
}

fn aad(header: &[u8]) -> Aad<Vec<u8>> {
    Aad::from([PREFIX.as_bytes(), header].concat())
}

fn phrase(data: &[u8], pass: &str) -> Result<Mnemonic> {
    let mut value = Zeroizing::new(data[HEADER..].to_vec());
    let bytes = super::vault::derived(pass, &data[1..17])?
        .open_in_place(
            Nonce::assume_unique_for_key(data[17..HEADER].try_into().unwrap()),
            aad(&data[..HEADER]),
            &mut value,
        )
        .map_err(|_| anyhow!(DENIED))?;
    Mnemonic::from_entropy(bytes).map_err(|_| anyhow!(INVALID))
}

fn decode(text: &str, test: bool) -> Result<[u8; LEN]> {
    let mut data = [0; LEN];
    let raw = text.trim().strip_prefix(PREFIX).context(INVALID)?;
    ensure!(
        raw.len() == 82 && URL_SAFE_NO_PAD.decode_slice(raw, &mut data).ok() == Some(LEN),
        INVALID
    );
    ensure!(
        data[0] == u8::from(test),
        "备份网络不匹配，请切换主网或测试网"
    );
    Ok(data)
}

pub(crate) struct Account {
    test: bool,
    pub backup: String,
    pub addresses: Vec<(Entry, &'static str)>,
}

impl Account {
    pub fn create(test: bool, pass: &str) -> Result<Self> {
        super::vault::validate_password(pass)?;
        let mut data = Zeroizing::new([0u8; LEN]);
        let (header, body) = data.split_at_mut(HEADER);
        header[0] = u8::from(test);
        let random = SystemRandom::new();
        random
            .fill(&mut header[1..])
            .and_then(|_| random.fill(&mut body[..16]))
            .map_err(|_| anyhow!("无法生成钱包"))?;
        let tag = super::vault::derived(pass, &header[1..17])?
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(header[17..].try_into().unwrap()),
                aad(header),
                &mut body[..16],
            )
            .map_err(|_| anyhow!("无法加密钱包"))?;
        body[16..].copy_from_slice(tag.as_ref());
        // Use exactly the same authenticated recovery path before saving a new account.
        Self::open(
            test,
            &format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(&data[..])),
            pass,
        )
    }
    pub fn open(test: bool, backup: &str, pass: &str) -> Result<Self> {
        let data = decode(backup, test)?;
        let mnemonic = phrase(&data, pass)?;
        Ok(Self {
            test,
            backup: backup.trim().to_owned(),
            addresses: addresses(&mnemonic, test)?,
        })
    }
    pub fn install(&self, store: &Store) -> Result<()> {
        store
            .compare_set(key(self.test), None, &serde_json::to_string(&self.backup)?)
            .context("已有钱包或存储失败，未覆盖")
    }
    pub fn words(test: bool, backup: &str, pass: &str) -> Result<Zeroizing<String>> {
        let data = decode(backup, test)?;
        Ok(Zeroizing::new(phrase(&data, pass)?.to_string()))
    }
}

fn base58(prefix: &[u8], hash: &[u8]) -> String {
    bs58::encode([prefix, hash].concat())
        .with_check()
        .into_string()
}

fn address(net: &Network, public: &PublicKey) -> Result<String> {
    if net.evm() || matches!(net.id, "tron" | "nile" | "shasta") {
        let digest = Keccak256::digest(&public.serialize_uncompressed()[1..]);
        if net.evm() {
            let mut text = String::from("0x");
            use std::fmt::Write;
            for b in &digest[12..] {
                write!(text, "{b:02x}")?;
            }
            return Ok(text);
        }
        return Ok(base58(&[0x41], &digest[12..]));
    }
    let hash = hash160::Hash::hash(&public.serialize()).to_byte_array();
    Ok(match net.id {
        "btc" | "btc-test4" | "btc-signet" | "ltc" => {
            let hrp = match net.id {
                "ltc" => "ltc",
                "btc" => "bc",
                _ => "tb",
            };
            bech32::segwit::encode_v0(bech32::Hrp::parse(hrp)?, &hash)?
        }
        "doge" => base58(&[0x1e], &hash),
        "zec" => base58(&[0x1c, 0xb8], &hash),
        "zec-test" => base58(&[0x1d, 0x25], &hash),
        _ => bail!("不支持的网络"),
    })
}

fn addresses(mnemonic: &Mnemonic, test: bool) -> Result<Vec<(Entry, &'static str)>> {
    // Same first account paths across compatible networks. Main and test use
    // distinct random entropies, authenticated headers and database slots.
    let seed = Zeroizing::new(mnemonic.to_seed_normalized(""));
    let secp = Secp256k1::new();
    let mut master = Xpriv::new_master(NetworkKind::Main, &seed[..])?;
    let mut keys = std::collections::HashMap::new();
    let signer = ExtendedSigningKey::from_seed(&seed[..])?
        .derive(&SOL.parse::<ed25519_dalek_bip32::DerivationPath>()?)?;
    let sol = bs58::encode(signer.verifying_key().to_bytes()).into_string();
    let mut result = Vec::new();
    for net in if test { TESTNETS } else { NETWORKS } {
        let path = match net.id {
            _ if net.evm() => EVM,
            "tron" | "nile" | "shasta" => TRON,
            "sol" | "sol-dev" | "sol-test" => SOL,
            "btc" => "m/84'/0'/0'/0/0",
            "btc-test4" | "btc-signet" => "m/84'/1'/0'/0/0",
            "ltc" => "m/84'/2'/0'/0/0",
            "doge" => "m/44'/3'/0'/0/0",
            "zec" => "m/44'/133'/0'/0/0",
            "zec-test" => "m/44'/1'/0'/0/0",
            _ => continue,
        };
        let text = if path == SOL {
            sol.clone()
        } else {
            if let std::collections::hash_map::Entry::Vacant(entry) = keys.entry(path) {
                let mut child = master.derive_priv(&secp, &path.parse::<DerivationPath>()?)?;
                entry.insert(PublicKey::from_secret_key(&secp, &child.private_key));
                child.private_key.non_secure_erase();
            }
            address(net, &keys[path])?
        };
        result.push((net.validate(&text, "", false)?, path));
    }
    master.private_key.non_secure_erase();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_addresses_are_reproducible() {
        // Public BIP84 vector. Never send any funds to test fixtures.
        let phrase = Mnemonic::from_entropy(&[0; 16]).unwrap();
        let live = addresses(&phrase, false).unwrap();
        let tests = addresses(&phrase, true).unwrap();
        assert_eq!((live.len(), tests.len()), (21, 17));
        for (net, expected) in [
            ("btc", "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"),
            ("eth", "0x9858EfFD232B4033E47d90003D41EC34EcaEda94"),
            ("bsc", "0x9858EfFD232B4033E47d90003D41EC34EcaEda94"),
            ("tron", "TUEZSdKsoDHQMeZwihtdoBiN46zxhGWYdH"),
            ("sol", "HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk"),
            ("ltc", "ltc1qjmxnz78nmc8nq77wuxh25n2es7rzm5c2rkk4wh"),
            ("doge", "DBus3bamQjgJULBJtYXpEzDWQRwF5iwxgC"),
            ("zec", "t1XVXWCvpMgBvUaed4XDqWtgQgJSu1Ghz7F"),
            ("btc-test4", "tb1q6rz28mcfaxtmd6v789l9rrlrusdprr9pqcpvkl"),
            ("zec-test", "tmF1xjfhsSzhy55dmhorzTnKjtHhZmPKzts"),
        ] {
            let x = live
                .iter()
                .chain(&tests)
                .find(|(x, _)| x.net == net)
                .unwrap();
            assert_eq!(x.0.address, expected);
        }
        for (e, _) in live.iter().chain(&tests) {
            e.check().unwrap();
        }
    }
    #[test]
    fn encrypted_main_and_test_wallets_recover_and_never_replace_existing_data() {
        let pass = "Alpha-beta!42";
        assert!(Account::create(false, "tooShort").is_err());
        let wallet = Account::create(false, pass).unwrap();
        assert!(Account::open(true, &wallet.backup, pass).is_err());
        assert!(Account::open(false, &wallet.backup, "wrong").is_err());
        let mut tamper = decode(&wallet.backup, false).unwrap();
        tamper[0] = 1;
        assert!(Account::open(
            true,
            &format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(tamper)),
            pass
        )
        .is_err());
        let recovered = Account::open(false, &wallet.backup, pass).unwrap();
        assert_eq!(wallet.addresses, recovered.addresses);
        let words = Account::words(false, &wallet.backup, pass).unwrap();
        assert_eq!(words.split_whitespace().count(), 12);
        assert_eq!(
            addresses(
                &Mnemonic::parse_in_normalized(bip39::Language::English, &words).unwrap(),
                false
            )
            .unwrap(),
            wallet.addresses
        );
        let test = Account::create(true, pass).unwrap();
        assert_ne!(wallet.addresses[0].0.address, test.addresses[0].0.address);
        let dir = std::env::temp_dir().join(format!("multi-test-{}", std::process::id()));
        let store = Store::open(&dir).unwrap();
        wallet.install(&store).unwrap();
        assert!(recovered.install(&store).is_err());
        test.install(&store).unwrap();
        assert_eq!(saved(&store, false).unwrap().unwrap(), wallet.backup);
        assert_eq!(saved(&store, true).unwrap().unwrap(), test.backup);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
