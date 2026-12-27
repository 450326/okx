//! Public watch addresses. No seed, signing capability or arbitrary RPC URL is accepted here.
use super::{
    key,
    portfolio::{Holding, Summary},
    read_json,
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rust_decimal::Decimal as D;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as V};
use sha3::{Digest, Keccak256};
use std::collections::BTreeMap;

mod balances;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Family {
    Evm(u64, &'static str),
    Solana,
    Tron,
    Bitcoin,
    Ton,
    Zcash,
    Monero,
    Litecoin,
    Dogecoin,
}
pub struct Network {
    pub id: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    family: Family,
    pub test: bool,
    // Wallet Core coin id, not the EIP-155 network id.
    coin: Option<u32>,
}
use Family::*;
const fn network(
    id: &'static str,
    label: &'static str,
    unit: &'static str,
    family: Family,
    coin: Option<u32>,
) -> Network {
    Network {
        id,
        label,
        unit,
        family,
        test: false,
        coin,
    }
}
pub const NETWORKS: &[Network] = &[
    network(
        "eth",
        "Ethereum · ERC-20",
        "ETH",
        Evm(1, "ethereum"),
        Some(60),
    ),
    network("tron", "TRON · TRC-20", "TRX", Tron, Some(195)),
    network("sol", "Solana · SPL", "SOL", Solana, Some(501)),
    network(
        "bsc",
        "BNB Smart Chain · BEP-20",
        "BNB",
        Evm(56, "bsc"),
        Some(20000714),
    ),
    network("btc", "Bitcoin", "BTC", Bitcoin, Some(0)),
    network("ton", "TON", "TON", Ton, Some(607)),
    network("zec", "Zcash", "ZEC", Zcash, Some(133)),
    network("xmr", "Monero", "XMR", Monero, None),
    network(
        "arb",
        "Arbitrum One",
        "ETH",
        Evm(42161, "arbitrum-one"),
        Some(10042221),
    ),
    network("base", "Base", "ETH", Evm(8453, "base"), Some(8453)),
    network("op", "Optimism", "ETH", Evm(10, "optimism"), Some(10000070)),
    network(
        "pol",
        "Polygon PoS",
        "POL",
        Evm(137, "polygon-bor"),
        Some(966),
    ),
    network(
        "avax",
        "Avalanche C-Chain",
        "AVAX",
        Evm(43114, "avalanche-c-chain"),
        Some(10009000),
    ),
    network("ltc", "Litecoin", "LTC", Litecoin, Some(2)),
    network("doge", "Dogecoin", "DOGE", Dogecoin, Some(3)),
    network("linea", "Linea", "ETH", Evm(59144, "linea"), Some(59144)),
    network(
        "scroll",
        "Scroll",
        "ETH",
        Evm(534352, "scroll"),
        Some(534352),
    ),
    network("celo", "Celo", "CELO", Evm(42220, "celo"), Some(52752)),
    network("opbnb", "opBNB", "BNB", Evm(204, "opbnb"), Some(204)),
    network("mantle", "Mantle", "MNT", Evm(5000, "mantle"), Some(5000)),
    network(
        "gnosis",
        "Gnosis",
        "XDAI",
        Evm(100, "gnosis"),
        Some(10000100),
    ),
    network("unichain", "Unichain", "ETH", Evm(130, "unichain"), None),
    network("bera", "Berachain", "BERA", Evm(80094, "berachain"), None),
];

const fn testnet(
    id: &'static str,
    label: &'static str,
    unit: &'static str,
    family: Family,
) -> Network {
    Network {
        test: true,
        ..network(id, label, unit, family, None)
    }
}

// Separate IDs even when a mainnet and its testnets share the same address encoding.
// Never reuse a mainnet wallet's coin id for a test network.
pub const TESTNETS: &[Network] = &[
    testnet(
        "sepolia",
        "Ethereum Sepolia",
        "ETH",
        Evm(11155111, "ethereum-sepolia"),
    ),
    testnet(
        "bsc-test",
        "BNB Smart Chain Testnet",
        "BNB",
        Evm(97, "bsc-testnet"),
    ),
    testnet("nile", "TRON Nile", "TRX", Tron),
    testnet("shasta", "TRON Shasta", "TRX", Tron),
    testnet("sol-dev", "Solana Devnet", "SOL", Solana),
    testnet("sol-test", "Solana Testnet", "SOL", Solana),
    testnet("btc-test4", "Bitcoin Testnet4", "BTC", Bitcoin),
    testnet("btc-signet", "Bitcoin Signet", "BTC", Bitcoin),
    testnet("ton-test", "TON Testnet", "TON", Ton),
    testnet("zec-test", "Zcash Testnet", "ZEC", Zcash),
    testnet("xmr-test", "Monero Testnet", "XMR", Monero),
    testnet("xmr-stage", "Monero Stagenet", "XMR", Monero),
    testnet(
        "arb-sepolia",
        "Arbitrum Sepolia",
        "ETH",
        Evm(421614, "arbitrum-sepolia"),
    ),
    testnet(
        "base-sepolia",
        "Base Sepolia",
        "ETH",
        Evm(84532, "base-sepolia"),
    ),
    testnet(
        "op-sepolia",
        "OP Sepolia",
        "ETH",
        Evm(11155420, "optimism-sepolia"),
    ),
    testnet(
        "amoy",
        "Polygon Amoy",
        "POL",
        Evm(80002, "polygon-amoy-bor"),
    ),
    testnet(
        "fuji",
        "Avalanche Fuji",
        "AVAX",
        Evm(43113, "avalanche-fuji-c-chain"),
    ),
    testnet(
        "hoodi",
        "Ethereum Hoodi",
        "ETH",
        Evm(560048, "ethereum-hoodi"),
    ),
    testnet(
        "linea-sepolia",
        "Linea Sepolia",
        "ETH",
        Evm(59141, "linea-sepolia"),
    ),
    testnet(
        "opbnb-test",
        "opBNB Testnet",
        "BNB",
        Evm(5611, "opbnb-testnet"),
    ),
];

const INVALID: &str = "地址或校验码不匹配，请确认网络";
fn evm_address(address: &str) -> Result<String> {
    let digits = address.strip_prefix("0x").context(INVALID)?;
    ensure!(
        digits.len() == 40
            && digits.bytes().all(|b| b.is_ascii_hexdigit())
            && digits.bytes().any(|b| b != b'0'),
        INVALID
    );
    let lower = digits.to_ascii_lowercase();
    let digest = Keccak256::digest(lower.as_bytes());
    let mut checked = String::from("0x");
    for (idx, c) in lower.bytes().enumerate() {
        let high = digest[idx / 2] & (if idx % 2 == 0 { 0x80 } else { 8 }) != 0;
        checked.push(char::from(if high { c.to_ascii_uppercase() } else { c }));
    }
    ensure!(
        digits == lower || digits == digits.to_ascii_uppercase() || checked == address,
        INVALID
    );
    Ok(checked)
}
fn base58check(address: &str, versions: &[u8]) -> Result<String> {
    let bytes = bs58::decode(address)
        .with_check(None)
        .into_vec()
        .ok()
        .context(INVALID)?;
    ensure!(
        bytes.len() == 21 && versions.contains(&bytes[0]) && bytes[1..].iter().any(|b| *b != 0),
        INVALID
    );
    Ok(address.to_string())
}
fn segwit(addr: &str, hrp: &str) -> Result<String> {
    let (prefix, version, program) = bech32::segwit::decode(addr).ok().context(INVALID)?;
    ensure!(
        prefix.to_string().eq_ignore_ascii_case(hrp)
            && (version.to_u8() == 0 || (version.to_u8() == 1 && program.len() == 32)),
        INVALID
    );
    Ok(addr.to_ascii_lowercase())
}
fn ton(address: &str, test: bool) -> Result<(String, String)> {
    let raw = address.replace('+', "-").replace('/', "_");
    let data = URL_SAFE_NO_PAD.decode(raw).ok().context(INVALID)?;
    ensure!(
        data.len() == 36
            && (data[0] & 0x80 != 0) == test
            && matches!(data[0] & 0x7f, 0x11 | 0x51)
            && matches!(data[1], 0 | 255)
            && data[2..34].iter().any(|b| *b != 0),
        INVALID
    );
    let crc = crc::Crc::<u16>::new(&crc::CRC_16_XMODEM);
    ensure!(
        data[34..] == crc.checksum(&data[..34]).to_be_bytes(),
        INVALID
    );
    // Query the account, but preserve the sender's original bounce flag in the receiving QR.
    let account = format!(
        "{}:{}",
        data[1] as i8,
        data[2..34]
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect::<String>()
    );
    Ok((URL_SAFE_NO_PAD.encode(&data), account))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub net: String,
    pub address: String,
    pub contract: String,
    pub local_rpc: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_price: Option<D>,
}
impl Network {
    pub fn evm(&self) -> bool {
        matches!(self.family, Evm(..))
    }
    pub fn validate(&self, text: &str, contract: &str, local_rpc: bool) -> Result<Entry> {
        let text = text.trim();
        ensure!(
            (20..=512).contains(&text.len())
                && text.is_ascii()
                && !text.contains(char::is_whitespace),
            INVALID
        );
        let address = match self.family {
            Evm(..) => evm_address(text)?,
            Tron => base58check(text, &[0x41])?,
            Bitcoin if self.test && text.to_ascii_lowercase().starts_with("tb1") => {
                segwit(text, "tb")?
            }
            Bitcoin if self.test => base58check(text, &[111, 196])?,
            Bitcoin if text.to_ascii_lowercase().starts_with("bc1") => segwit(text, "bc")?,
            Bitcoin => base58check(text, &[0, 5])?,
            Litecoin if text.to_ascii_lowercase().starts_with("ltc1") => segwit(text, "ltc")?,
            Litecoin => base58check(text, &[48, 50])?,
            Dogecoin => base58check(text, &[30, 22])?,
            Solana => {
                ensure!(
                    key(text)? != [0; 32] && !matches!(text, super::SOL | super::USDC),
                    INVALID
                );
                text.to_owned()
            }
            Ton => ton(text, self.test)?.0,
            Zcash => {
                let prefixes = if self.test {
                    ["tm", "t2", "ztestsapling1", "utest1"]
                } else {
                    ["t1", "t3", "zs1", "u1"]
                };
                ensure!(prefixes.iter().any(|p| text.starts_with(p)), INVALID);
                let a = zcash_address::ZcashAddress::try_from_encoded(text)
                    .ok()
                    .context(INVALID)?;
                ensure!(a.to_string() == text, INVALID);
                text.to_owned()
            }
            Monero => {
                ensure!(matches!(text.len(), 95 | 106), INVALID);
                let a = text.parse::<monero::Address>().ok().context(INVALID)?;
                ensure!(
                    a.network
                        == match self.id {
                            "xmr-test" => monero::Network::Testnet,
                            "xmr-stage" => monero::Network::Stagenet,
                            _ => monero::Network::Mainnet,
                        }
                        && a.to_string() == text,
                    INVALID
                );
                text.to_owned()
            }
        };
        let contract = if contract.trim().is_empty() {
            String::new()
        } else if self.test && self.family == Solana {
            let mint = contract.trim();
            ensure!(key(mint)? != [0; 32] && mint != super::SOL, INVALID);
            mint.to_owned()
        } else if self.family == Tron {
            base58check(contract.trim(), &[0x41])?
        } else {
            ensure!(self.evm(), "该网络不支持添加合约");
            evm_address(contract.trim())?
        };
        ensure!(!local_rpc || self.family == Monero, INVALID);
        Ok(Entry {
            net: self.id.into(),
            address,
            contract,
            local_rpc,
            test_price: None,
        })
    }
}
pub fn network_by_id(id: &str) -> Result<&'static Network> {
    NETWORKS
        .iter()
        .chain(TESTNETS)
        .find(|n| n.id == id)
        .context("不支持的网络")
}
impl Entry {
    pub fn is_test(&self) -> bool {
        network_by_id(&self.net).is_ok_and(|n| n.test)
    }
    pub fn set_test_price(&mut self, price: Option<D>) -> Result<()> {
        if let Some(value) = price {
            ensure!(
                self.is_test()
                    && !self.contract.is_empty()
                    && value > D::ZERO
                    && !balances::known_test_token(&self.net, &self.contract),
                "请为自定义测试代币填写正数参考价"
            );
        }
        self.test_price = price;
        Ok(())
    }
    pub fn private(&self) -> bool {
        matches!(self.net.as_str(), "xmr" | "xmr-stage" | "xmr-test")
            || (matches!(self.net.as_str(), "zec" | "zec-test") && !self.address.starts_with('t'))
    }
    pub fn queryable(&self) -> bool {
        !self.private() || (self.local_rpc && !cfg!(any(target_os = "android", target_os = "ios")))
    }
    pub fn same(&self, other: &Self) -> bool {
        self.net == other.net
            && (self.address == other.address
                || (matches!(self.net.as_str(), "ton" | "ton-test")
                    && ton(&self.address, self.is_test())
                        .ok()
                        .zip(ton(&other.address, self.is_test()).ok())
                        .is_some_and(|(a, b)| a.1 == b.1)))
    }
    pub fn receive_payload(&self) -> Result<String> {
        self.check()?;
        let net = network_by_id(&self.net)?;
        if let (true, Evm(chain, _)) = (net.test, net.family) {
            return Ok(format!("ethereum:{}@{chain}", self.address));
        }
        Ok(self.address.clone())
    }
    pub fn wallet_link(&self) -> Option<String> {
        if self.private() {
            return None;
        }
        let network = network_by_id(&self.net).ok()?;
        if network.test {
            let Evm(chain, _) = network.family else {
                return None;
            };
            self.check().ok()?;
            return Some(format!(
                "https://link.metamask.io/send/{}@{chain}",
                self.address
            ));
        }
        let unit = network.coin?;
        Some(format!(
            "https://link.trustwallet.com/open_coin?asset=c{unit}"
        ))
    }
    pub fn check(&self) -> Result<()> {
        let mut canonical =
            network_by_id(&self.net)?.validate(&self.address, &self.contract, self.local_rpc)?;
        canonical.set_test_price(self.test_price)?;
        ensure!(canonical == *self, INVALID);
        Ok(())
    }
}
pub use balances::{fetch, fetch_test, prices};

#[cfg(test)]
mod tests {
    use super::*;
    const EVM: &str = "0x52908400098527886E0F7030069857D2E4169EE7";
    const TON_ADDR: &str = "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs";
    pub(super) const XMR:&str="4ADT1BtbxqEWeMKp9GgPr2NeyJXXtNxvoDawpyA4WpzFcGcoHUvXeijE66DNfohE9r1bQYaBiQjEtKE7CtkTdLwiDznFzra";
    const ZS: &str =
        "zs1z7rejlpsa98s2rrrfkwmaxu53e4ue0ulcrw0h4x5g8jl04tak0d3mm47vdtahatqrlkngh9slya";
    #[test]
    fn addresses_are_checked_per_network() {
        for (i, net) in NETWORKS.iter().enumerate() {
            assert!(NETWORKS[..i].iter().all(|n| n.id != net.id));
            assert!(net
                .validate("https://example.org/?a=invalid", "", false)
                .is_err());
            if net.evm() {
                let a = net.validate(EVM, "", false).unwrap();
                let b = net.validate(&EVM.to_ascii_lowercase(), "", false).unwrap();
                assert!(a.same(&b));
                assert_eq!(a.address, EVM);
                assert!(net
                    .validate("0x52908400098527886e0F7030069857D2E4169EE7", "", false)
                    .is_err());
                assert!(net.validate(EVM, "", true).is_err());
            }
        }
        for (network, address) in [
            ("btc", "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"),
            ("btc", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"),
            ("tron", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t"),
            ("ton", TON_ADDR),
            ("zec", "t3aPMe94jMKyrgkbH5SSukimvdMFJ59EFhP"),
            ("zec", ZS),
            ("xmr", XMR),
        ] {
            let n = network_by_id(network).unwrap();
            let e = n.validate(address, "", false).unwrap();
            assert!(e.check().is_ok());
            let mut bad = address.to_owned();
            bad.pop();
            bad.push(if address.ends_with('3') { '4' } else { '3' });
            assert!(n.validate(&bad, "", false).is_err(), "{network}");
            assert!(n
                .validate(&format!("{address}?amount=100"), "", false)
                .is_err());
            if network == "xmr" || address == ZS {
                assert!(e.private() && !e.queryable() && e.wallet_link().is_none());
                assert!(fetch(&e, &BTreeMap::new()).is_err());
            }
        }
        let eth = network_by_id("eth")
            .unwrap()
            .validate(EVM, "", false)
            .unwrap();
        let bsc = network_by_id("bsc")
            .unwrap()
            .validate(EVM, "", false)
            .unwrap();
        assert!(!eth.same(&bsc));
        assert_eq!(
            bsc.wallet_link().unwrap(),
            "https://link.trustwallet.com/open_coin?asset=c20000714"
        );
        assert!(network_by_id("btc")
            .unwrap()
            .validate(EVM, "", false)
            .is_err());
        assert!(network_by_id("unknown").is_err());
    }
    #[test]
    fn test_addresses_and_external_links_cannot_fall_back_to_mainnet() -> Result<()> {
        let mut ids = std::collections::BTreeSet::new();
        for n in NETWORKS.iter().chain(TESTNETS) {
            assert!(ids.insert(n.id));
            if n.test {
                assert!(n.coin.is_none());
                if let Evm(chain, _) = n.family {
                    let e = n.validate(EVM, "", false)?;
                    assert!(!e.same(&network_by_id("eth")?.validate(EVM, "", false)?));
                    assert_eq!(
                        e.wallet_link().unwrap(),
                        format!("https://link.metamask.io/send/{EVM}@{chain}")
                    );
                    assert!(NETWORKS
                        .iter()
                        .all(|m| !matches!(m.family,Evm(id,_) if id==chain)));
                    assert_eq!(e.receive_payload()?, format!("ethereum:{EVM}@{chain}"));
                    let mut bad = e;
                    bad.address.push_str("?amount=1");
                    assert!(bad.wallet_link().is_none());
                }
            }
        }
        let btc = bs58::encode([&[111u8][..], &[12u8; 20]].concat())
            .with_check()
            .into_string();
        let mut ton = URL_SAFE_NO_PAD.decode(TON_ADDR)?;
        ton[0] |= 0x80;
        let checksum = crc::Crc::<u16>::new(&crc::CRC_16_XMODEM)
            .checksum(&ton[..34])
            .to_be_bytes();
        ton[34..].copy_from_slice(&checksum);
        let ton = URL_SAFE_NO_PAD.encode(ton);
        for (main, test, real, addr) in [
            (
                "btc",
                "btc-test4",
                "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa",
                btc.as_str(),
            ),
            ("ton", "ton-test", TON_ADDR, ton.as_str()),
            (
                "zec",
                "zec-test",
                "t3aPMe94jMKyrgkbH5SSukimvdMFJ59EFhP",
                "tm9iMLAuYMzJ6jtFLcA7rzUmfreGuKvr7Ma",
            ),
        ] {
            let t = network_by_id(test)?;
            let e = t.validate(addr, "", false)?;
            assert!(e.is_test() && e.wallet_link().is_none() && e.queryable());
            assert!(network_by_id(main)?.validate(addr, "", false).is_err());
            assert!(t.validate(real, "", false).is_err());
        }
        let mut xmr = XMR.parse::<monero::Address>()?;
        for (id, net) in [
            ("xmr-stage", monero::Network::Stagenet),
            ("xmr-test", monero::Network::Testnet),
        ] {
            xmr.network = net;
            let n = network_by_id(id)?;
            let e = n.validate(&xmr.to_string(), "", false)?;
            assert!(e.private() && !e.queryable() && e.wallet_link().is_none());
            assert!(fetch_test(&e, &BTreeMap::new()).is_err());
            let opted = n.validate(&e.address, "", true)?;
            assert!(opted.private() && opted.wallet_link().is_none());
            assert_eq!(
                opted.queryable(),
                !cfg!(any(target_os = "android", target_os = "ios"))
            );
            assert!(n.validate(XMR, "", false).is_err());
        }
        Ok(())
    }

    #[test]
    fn ton_bounce_flag_does_not_duplicate_the_balance() {
        let n = network_by_id("ton").unwrap();
        let e = n.validate(TON_ADDR, "", false).unwrap();
        let mut bytes = URL_SAFE_NO_PAD.decode(TON_ADDR).unwrap();
        bytes[0] = 0x51;
        let crc = crc::Crc::<u16>::new(&crc::CRC_16_XMODEM).checksum(&bytes[..34]);
        bytes[34..].copy_from_slice(&crc.to_be_bytes());
        let alt = n
            .validate(&URL_SAFE_NO_PAD.encode(bytes), "", false)
            .unwrap();
        assert_ne!(e.address, alt.address);
        assert!(e.same(&alt));
    }
}
