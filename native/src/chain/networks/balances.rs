use super::*;
use std::time::Duration;

pub type Prices = BTreeMap<String, D>;
const USD: &[(&str, &str)] = &[
    ("BTC", "bitcoin"),
    ("ETH", "ethereum"),
    ("BNB", "binancecoin"),
    ("USDC", "usd-coin"),
    ("USDT", "tether"),
    ("DOGE", "dogecoin"),
    ("LTC", "litecoin"),
    ("TRX", "tron"),
    ("SOL", "solana"),
    ("TON", "the-open-network"),
    ("POL", "polygon-ecosystem-token"),
    ("ZEC", "zcash"),
    ("XMR", "monero"),
    ("AVAX", "avalanche-2"),
    ("MNT", "mantle"),
    ("CELO", "celo"),
    ("XDAI", "xdai"),
    ("BERA", "berachain-bera"),
];
fn positive(v: &V) -> Option<D> {
    match v {
        V::String(s) => s.parse::<D>().ok(),
        V::Number(n) => n.to_string().parse().ok(),
        _ => None,
    }
    .filter(|x| *x > D::ZERO)
}
pub fn prices() -> Prices {
    let mut out = Prices::new();
    let ids = USD.iter().map(|x| x.1).collect::<Vec<_>>().join(",");
    let query=format!("https://api.coingecko.com/api/v3/simple/price?ids={ids}&vs_currencies=usd&include_last_updated_at=true");
    if let Ok(v) = super::super::get(&query) {
        for (unit, id) in USD {
            let current = v[*id]["last_updated_at"]
                .as_i64()
                .is_some_and(|stamp| stamp.abs_diff(crate::book::now()) < 3600);
            if let Some(p) = positive(&v[*id]["usd"]).filter(|_| current) {
                out.insert((*unit).into(), p);
            }
        }
    }
    if out.len() != USD.len() {
        let url = concat!(
            "https://api.kraken.com/0/public/Ticker?pair=BTCUSD,ETHUSD,USDCUSD,USDTUSD,",
            "XMRUSD,ZECUSD,TRXUSD,TONUSD,LTCUSD,DOGEUSD,AVAXUSD,POLUSD,BNBUSD,SOLUSD"
        );
        if let Ok(v) = super::super::get(url) {
            for (symbol, unit) in [
                ("BNBUSD", "BNB"),
                ("SOLUSD", "SOL"),
                ("XXBTZUSD", "BTC"),
                ("XETHZUSD", "ETH"),
                ("USDCUSD", "USDC"),
                ("USDTZUSD", "USDT"),
                ("USDTUSD", "USDT"),
                ("XXMRZUSD", "XMR"),
                ("XZECZUSD", "ZEC"),
                ("TRXUSD", "TRX"),
                ("TONUSD", "TON"),
                ("XLTCZUSD", "LTC"),
                ("XDGUSD", "DOGE"),
                ("AVAXUSD", "AVAX"),
                ("POLUSD", "POL"),
            ] {
                if let Some(price) = positive(&v["result"][symbol]["c"][0]) {
                    out.entry(unit.into()).or_insert(price);
                }
            }
        }
    }
    out
}
fn decimal(n: u128, dp: u32) -> Result<D> {
    ensure!(dp <= 28, "精度异常");
    Ok(D::try_from_i128_with_scale(i128::try_from(n)?, dp)?)
}
fn raw(v: &V, dp: u32) -> Result<D> {
    let n = match v {
        V::Number(n) => n.as_u64().context("余额异常")? as u128,
        V::String(s) => s.parse::<u128>()?,
        _ => bail!("余额暂不可用"),
    };
    decimal(n, dp)
}
fn hex(v: &V) -> Result<u128> {
    let s = v
        .as_str()
        .and_then(|s| s.strip_prefix("0x"))
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .context("节点数据异常")?;
    Ok(u128::from_str_radix(s, 16)?)
}

#[derive(Default)]
struct Coins {
    rows: Vec<(String, String, D)>,
    partial: bool,
}
impl Coins {
    fn add(&mut self, symbol: &str, contract: &str, amount: D) {
        self.rows.push((symbol.into(), contract.into(), amount))
    }
    fn summary(self, prices: &Prices) -> Summary {
        self.priced(|name, _| prices.get(name).copied())
    }
    fn priced(self, price: impl Fn(&str, &str) -> Option<D>) -> Summary {
        let mut s = Summary {
            partial: self.partial,
            ..Default::default()
        };
        for (name, id, n) in self.rows {
            let unit_price = price(&name, &id);
            let usd = if n.is_zero() {
                Some(D::ZERO)
            } else {
                unit_price.and_then(|p| p.checked_mul(n))
            };
            if let Some(v) = usd.and_then(|p| p.checked_add(s.total.unwrap_or_default())) {
                s.total = Some(v);
            } else {
                s.partial = true
            }
            s.holdings.push(Holding {
                name,
                id,
                quantity: n.normalize().to_string(),
                unit_price,
                usd,
            });
        }
        if s.partial && s.total == Some(D::ZERO) {
            s.total = None
        }
        s
    }
}
fn evm_tokens(net: &str) -> &'static [(&'static str, &'static str, u32)] {
    match net {
        // Circle's test deployments, scoped to their chain. No token discovery by ticker.
        "sepolia" => &[("USDC", "0x1c7d4b196cb0c7b01d743fbc6116a902379c7238", 6)],
        "arb-sepolia" => &[("USDC", "0x75faf114eafb1bdbe2f0316df893fd58ce46aa4d", 6)],
        "linea-sepolia" => &[("USDC", "0xfece4462d57bd51a6a552365a011b95f0e16d9b7", 6)],
        "base-sepolia" => &[("USDC", "0x036cbd53842c5426634e7929541ec2318f3dcf7e", 6)],
        "op-sepolia" => &[("USDC", "0x5fd84259d66cd46123540766be93dfe6d43130d7", 6)],
        "fuji" => &[("USDC", "0x5425890298aed601595a70ab815c96711a31bc65", 6)],
        "amoy" => &[("USDC", "0x41e94eb019c0762f9bfcf9fb1e58725bfb0e7582", 6)],
        "eth" => &[
            ("USDT", "0xdac17f958d2ee523a2206206994597c13d831ec7", 6),
            ("USDC", "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48", 6),
        ],
        "bsc" => &[
            ("USDT", "0x55d398326f99059ff775485246999027b3197955", 18),
            ("USDC", "0x8ac76a51cc950d9822d68b83fe1ad97b32cd580d", 18),
        ],
        "op" => &[("USDC", "0x0b2c639c533813f4aa9d7837caf62653d097ff85", 6)],
        "base" => &[("USDC", "0x833589fcd6edb6e08f4c7c32d4f71b54bda02913", 6)],
        "pol" => &[("USDC", "0x3c499c542cef5e3811e1192ce70d8cc03d5c3359", 6)],
        "arb" => &[("USDC", "0xaf88d065e77c8cc2239327c5edb3a432268e5831", 6)],
        "avax" => &[("USDC", "0xb97ef9ef8734c71904d8002f8b6bc66dd9c48a6e", 6)],
        _ => &[],
    }
}
fn evm(entry: &Entry, network: &Network, chain: u64, host: &str) -> Result<Coins> {
    let url = if chain == 8453 {
        "https://mainnet.base.org".to_string()
    } else {
        format!("https://{host}-rpc.publicnode.com")
    };
    let backup = match chain {
        1 => Some("https://ethereum.publicnode.com"),
        56 => Some("https://bsc-dataseed.bnbchain.org"),
        8453 => Some("https://base-rpc.publicnode.com"),
        84532 => Some("https://sepolia.base.org"),
        11155111 => Some("https://sepolia.drpc.org"),
        97 => Some("https://bsc-testnet-dataseed.bnbchain.org"),
        421614 => Some("https://arbitrum-sepolia.drpc.org"),
        11155420 => Some("https://sepolia.optimism.io"),
        43113 => Some("https://avalanche-fuji.drpc.org"),
        80002 => Some("https://rpc-amoy.polygon.technology"),
        _ => None,
    };
    let primary = read_evm(entry, network, chain, &url);
    let Some(backup) = backup else { return primary };
    if primary.as_ref().is_ok_and(|c| !c.partial) {
        return primary;
    }
    // A replacement response must stand alone. Never combine balances across RPC snapshots.
    match read_evm(entry, network, chain, backup) {
        Ok(secondary) if !secondary.partial || primary.is_err() => Ok(secondary),
        _ => primary,
    }
}
fn read_evm(entry: &Entry, network: &Network, chain: u64, url: &str) -> Result<Coins> {
    let agent = super::super::agent();
    let call = |method: &str, params: V| -> Result<u128> {
        let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        let v = read_json(agent.post(url), Some(&body))?;
        ensure!(v["id"] == 1 && v["error"].is_null(), "节点拒绝请求");
        hex(&v["result"])
    };
    ensure!(
        call("eth_chainId", json!([]))? == u128::from(chain),
        "网络编号不匹配"
    );
    let balance = decimal(
        call("eth_getBalance", json!([entry.address, "latest"]))?,
        18,
    )?;
    let mut assets = Coins::default();
    assets.add(network.unit, "", balance);
    let selector = format!("0x70a08231{:0>64}", &entry.address[2..]);
    let mut tokens = evm_tokens(network.id).to_vec();
    if !entry.contract.is_empty()
        && !tokens
            .iter()
            .any(|t| t.1.eq_ignore_ascii_case(&entry.contract))
    {
        tokens.push(("ERC-20", &entry.contract, u32::MAX))
    }
    for (unit, contract, precision) in tokens {
        let read = |data: &str| call("eth_call", json!([{"to":contract,"data":data},"latest"]));
        let amount = read(&selector).and_then(|n| {
            let dp = if precision == u32::MAX {
                u32::try_from(read("0x313ce567")?)?
            } else {
                precision
            };
            decimal(n, dp)
        });
        match amount {
            Ok(n) => assets.add(unit, contract, n),
            Err(_) => assets.partial = true,
        }
    }
    Ok(assets)
}
fn btc(v: &V, address: &str) -> Result<D> {
    ensure!(v["address"] == address, INVALID);
    let stats = &v["chain_stats"];
    let received = raw(&stats["funded_txo_sum"], 8)?;
    let spent = raw(&stats["spent_txo_sum"], 8)?;
    ensure!(received >= spent, "余额异常");
    Ok(received - spent)
}
fn tron_host(id: &str) -> Result<&'static str> {
    match id {
        "tron" => Ok("https://api.trongrid.io"),
        "nile" => Ok("https://nile.trongrid.io"),
        "shasta" => Ok("https://api.shasta.trongrid.io"),
        _ => bail!(INVALID),
    }
}
fn tron(v: &V, address: &str, custom: &str, net: &str) -> Result<Coins> {
    ensure!(v["success"] == true, "TRON 查询失败");
    let rows = v["data"].as_array().context("TRON 查询失败")?;
    let mut assets = Coins::default();
    let Some(row) = rows.first() else {
        bail!("TRON 地址未激活")
    };
    let id = bs58::decode(address)
        .with_check(None)
        .into_vec()?
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect::<String>();
    ensure!(row["address"] == id || row["address"] == address, INVALID);
    assets.add(
        "TRX",
        "",
        if row.get("balance").is_none() {
            D::ZERO
        } else {
            raw(&row["balance"], 6)?
        },
    );
    let Some(tokens) = row["trc20"].as_array() else {
        assets.partial = true;
        return Ok(assets);
    };
    const USDT: &str = "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t";
    const USDC: &str = "TEkxiTehnzSmSe2XqrBj4w32RUN966rdz8";
    if net == "tron" {
        for (symbol, mint) in [("USDT", USDT), ("USDC", USDC)] {
            if let Some(v) = tokens.iter().find_map(|entry| entry.get(mint)) {
                assets.add(symbol, mint, raw(v, 6)?)
            }
        }
    }
    if !custom.is_empty() && (net != "tron" || !matches!(custom, USDC | USDT)) {
        let extra = || -> Result<D> {
            let amount = tokens
                .iter()
                .find_map(|t| t.get(custom))
                .context("未查询到合约余额")?;
            let v = read_json(
                super::super::agent().post(&format!(
                    "{}/wallet/triggerconstantcontract",
                    tron_host(net)?
                )),
                Some(&json!({
                    "owner_address":address,"contract_address":custom,"function_selector":"decimals()","visible":true
                })),
            )?;
            ensure!(v["result"]["result"] == true, "合约不可用");
            let dp = u32::from_str_radix(
                v["constant_result"][0].as_str().context("代币精度异常")?,
                16,
            )?;
            raw(amount, dp)
        };
        match extra() {
            Ok(n) => assets.add("TRC-20", custom, n),
            Err(_) => assets.partial = true,
        }
    }
    Ok(assets)
}
fn ton_coins(address: &str, test: bool) -> Result<Coins> {
    let host = if test {
        "testnet.tonapi.io"
    } else {
        "tonapi.io"
    };
    let url = format!("https://{host}/v2/accounts/{address}");
    let account = super::super::get(&url)?;
    ensure!(account["address"] == ton(address, test)?.1, INVALID);
    let mut c = Coins::default();
    c.add("TON", "", raw(&account["balance"], 9)?);
    if test {
        return Ok(c);
    }
    const JETTON: &str = "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs";
    let result = super::super::agent()
        .get(&format!("{url}/jettons/{JETTON}"))
        .call();
    if !matches!(result, Err(ureq::Error::Status(404, _))) {
        let amount = super::super::response(result).and_then(|v| {
            ensure!(
                v["jetton"]["address"] == ton(JETTON, false)?.1 && v["jetton"]["decimals"] == 6,
                INVALID
            );
            raw(&v["balance"], 6)
        });
        match amount {
            Ok(n) => c.add("USDT", JETTON, n),
            Err(_) => c.partial = true,
        }
    }
    Ok(c)
}
fn zec(address: &str, test: bool) -> Result<D> {
    let url = if test {
        ensure!(
            address.starts_with("tm") || address.starts_with("t2"),
            INVALID
        );
        "https://zcash-testnet-zebrad.gateway.tatum.io"
    } else {
        ensure!(
            address.starts_with("t1") || address.starts_with("t3"),
            INVALID
        );
        "https://zcash-mainnet-zebrad.gateway.tatum.io"
    };
    let v = read_json(
        super::super::agent().post(url),
        Some(
            &json!({"jsonrpc":"2.0","id":1,"method":"getaddressbalance","params":[{"addresses":[address]}]}),
        ),
    )?;
    ensure!(v["id"] == 1 && v["error"].is_null(), "查询失败");
    raw(&v["result"]["balance"], 8)
}
fn monero_balance(r: &V, address: &str) -> Result<D> {
    let row = r["per_subaddress"]
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|r| r["address"] == address && r["account_index"] == 0)
        })
        .context("本机钱包未找到该地址")?;
    raw(&row["balance"], 12)
}
fn monero_local() -> Result<V> {
    // Fixed loopback only. Do not send the entered address, keys or a user-supplied method.
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(3))
        .build();
    let v=super::super::response(agent.post("http://127.0.0.1:18083/json_rpc")
        .send_json(json!({"jsonrpc":"2.0","id":"balance","method":"get_balance","params":{"account_index":0,"strict":true}})))?;
    ensure!(
        v["id"] == "balance" && v["error"].is_null(),
        "本机钱包未连接"
    );
    Ok(v["result"].clone())
}
pub(super) fn known_test_token(net: &str, mint: &str) -> bool {
    (net == "sol-dev" && mint == "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU")
        || evm_tokens(net)
            .iter()
            .any(|(_, id, _)| id.eq_ignore_ascii_case(mint))
}
pub fn fetch(entry: &Entry, prices: &Prices) -> Result<Summary> {
    ensure!(!entry.is_test(), "请确认网络");
    Ok(read_coins(entry)?.summary(prices))
}
fn test_summary(entry: &Entry, coins: Coins, prices: &Prices) -> Summary {
    coins.priced(|unit, id| {
        if id.is_empty() {
            prices.get(unit).copied()
        } else if known_test_token(&entry.net, id) {
            prices.get("USDC").copied()
        } else if id == entry.contract {
            entry.test_price
        } else {
            None
        }
    })
}
pub fn fetch_test(entry: &Entry, prices: &Prices) -> Result<Summary> {
    ensure!(entry.is_test(), "请确认网络");
    Ok(test_summary(entry, read_coins(entry)?, prices))
}
fn read_coins(entry: &Entry) -> Result<Coins> {
    entry.check()?;
    let network = network_by_id(&entry.net)?;
    ensure!(entry.queryable(), "仅限收款");
    let address = &entry.address;
    let mut c = Coins::default();
    let amount = match network.family {
        Evm(chain, host) => return evm(entry, network, chain, host),
        Tron => {
            let host = tron_host(&entry.net)?;
            return tron(
                &super::super::get(&format!("{host}/v1/accounts/{address}"))?,
                address,
                &entry.contract,
                &entry.net,
            );
        }
        Ton => return ton_coins(address, network.test),
        Bitcoin => {
            let path = match network.id {
                "btc" => "",
                "btc-test4" => "/testnet4",
                "btc-signet" => "/signet",
                _ => bail!(INVALID),
            };
            let read = |host: &str| {
                btc(
                    &super::super::get(&format!("https://{host}{path}/api/address/{address}"))?,
                    address,
                )
            };
            match read("blockstream.info") {
                Err(_) if network.test => read("mempool.space")?,
                result => result?,
            }
        }
        Dogecoin | Litecoin => {
            let coin = network.id;
            let v = super::super::get(&format!(
                "https://api.blockcypher.com/v1/{coin}/main/addrs/{address}/balance"
            ))?;
            ensure!(v["address"] == *address, INVALID);
            raw(&v["balance"], 8)?
        }
        Zcash => zec(address, network.test)?,
        Monero => monero_balance(&monero_local()?, address)?,
        Solana if network.test => {
            let wallet = super::super::portfolio::test_wallet(network.id, address)?;
            c.partial = wallet.partial;
            for (mint, amount) in wallet.balances {
                let name = if mint.is_empty() {
                    "SOL"
                } else if known_test_token(network.id, &mint) {
                    "USDC"
                } else {
                    "SPL"
                };
                c.add(name, &mint, amount);
            }
            return Ok(c);
        }
        Solana => bail!("请合并 Solana 地址后查询"),
    };
    c.add(network.unit, "", amount);
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn do_not_mix_quantities_or_misprice_unknown_contracts() {
        let address = "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t";
        let r = json!({"success":true,"data":[{"address":address,"balance":1500000,"trc20":[{(address):"2345000"},{"USDT":"50000000"}]}]});
        let c = tron(&r, address, "", "tron").unwrap();
        assert_eq!(c.rows.len(), 2);
        let s = c.summary(&BTreeMap::from([
            ("TRX".into(), D::from(2)),
            ("USDT".into(), D::ONE),
        ]));
        assert_eq!(s.total, Some(D::new(5345, 3)));
        assert!(!s.partial);
        let r = json!({"address":"a","chain_stats":{"funded_txo_sum":890000,"spent_txo_sum":550000},"mempool_stats":{"funded_txo_sum":120000}});
        assert_eq!(btc(&r, "a").unwrap(), D::new(34, 4));
        assert!(btc(&r, "b").is_err());
        assert!(btc(&json!({"address":"a"}), "a").is_err());
        let mut assets = Coins::default();
        assets.add("ETH", "", D::from(2));
        assets.add("ERC-20", "0x...", D::from(700));
        let p = assets.summary(&BTreeMap::from([("ETH".into(), D::from(20))]));
        assert_eq!(p.total, Some(D::from(40)));
        assert!(p.partial && p.holdings[1].usd.is_none());
        assert!(decimal(u128::MAX, 18).is_err());
        assert!(decimal(100, 30).is_err());
        assert!(hex(&json!("0x")).is_err());
        for n in NETWORKS.iter().chain(TESTNETS) {
            for (_, contract, _) in evm_tokens(n.id) {
                assert!(evm_address(contract).is_ok(), "{contract}");
            }
        }
    }
    #[test]
    fn reference_prices_are_scoped_by_network_and_contract() -> Result<()> {
        let addr = "0x000000000000000000000000000000000000dEaD";
        let custom = "0x0000000000000000000000000000000000001234";
        let mut e = network_by_id("sepolia")?.validate(addr, custom, false)?;
        ensure!(
            fetch(&e, &Prices::new()).is_err(),
            "mainnet accepted a test address"
        );
        let mut main = network_by_id("eth")?.validate(addr, custom, false)?;
        assert!(main.set_test_price(Some(D::ONE)).is_err());
        assert!(fetch_test(&main, &Prices::new()).is_err());
        let prices = Prices::from([("ETH".into(), D::from(11)), ("USDC".into(), D::ONE)]);
        let mut c = Coins::default();
        c.add("ETH", "", D::from(3));
        c.add("USDC", evm_tokens("sepolia")[0].1, D::from(2));
        c.add("ERC-20", custom, D::from(5));
        c.add("USDC", evm_tokens("eth")[1].1, D::from(999));
        assert!(e.set_test_price(Some(D::ZERO)).is_err());
        e.set_test_price(Some(D::new(75, 2)))?;
        let s = test_summary(&e, c, &prices);
        assert_eq!(s.total, Some(D::new(3875, 2)));
        assert_eq!(s.holdings[2].unit_price, Some(D::new(75, 2)));
        assert!(s.holdings[3].usd.is_none() && s.partial);
        assert_eq!(tron_host("nile")?, "https://nile.trongrid.io");
        assert!(tron_host("any").is_err());
        Ok(())
    }
    #[test]
    #[ignore = "Public test network read-only queries"]
    fn live_test_networks() {
        let mut bytes = URL_SAFE_NO_PAD
            .decode("EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs")
            .unwrap();
        bytes[0] |= 0x80;
        let checksum = crc::Crc::<u16>::new(&crc::CRC_16_XMODEM)
            .checksum(&bytes[..34])
            .to_be_bytes();
        bytes[34..].copy_from_slice(&checksum);
        let ton = URL_SAFE_NO_PAD.encode(bytes);
        let btc = bs58::encode([&[111u8][..], &[12u8; 20]].concat())
            .with_check()
            .into_string();
        let sample = bs58::encode([2u8; 32]).into_string();
        let mut failed = vec![];
        for group in TESTNETS.chunks(5) {
            std::thread::scope(|scope| {
                let mut jobs = Vec::new();
                for net in group {
                    let addr = match net.family {
                        Evm(..) => "0x000000000000000000000000000000000000dead",
                        Solana => &sample,
                        Bitcoin => &btc,
                        Ton => &ton,
                        Zcash => "tm9iMLAuYMzJ6jtFLcA7rzUmfreGuKvr7Ma",
                        Tron => "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t",
                        _ => continue,
                    };
                    jobs.push((
                        net.id,
                        scope.spawn(move || {
                            let e = net.validate(addr, "", false)?;
                            // Public gateways can transiently drop connections during a sweep.
                            // Retry only transport failures, never a rejected network or address.
                            let mut result = read_coins(&e);
                            for _ in 0..2 {
                                if !result.as_ref().is_err_and(|err| {
                                    err.to_string() == "链上服务暂时不可用，请检查网络"
                                }) {
                                    break;
                                }
                                println!("{} retry after transport failure", net.id);
                                std::thread::sleep(Duration::from_secs(2));
                                result = read_coins(&e);
                            }
                            result
                        }),
                    ));
                }
                for (net, job) in jobs {
                    match job.join().unwrap() {
                        Ok(c) if !c.rows.is_empty() => {
                            println!("{net} ok {} partial={}", c.rows.len(), c.partial)
                        }
                        Err(err) => {
                            println!("{net} unavailable {err}");
                            failed.push(net);
                        }
                        _ => failed.push(net),
                    }
                }
            });
        }
        assert!(failed.is_empty(), "unavailable: {failed:?}");
    }
    #[test]
    fn xmr_only_counts_matching_account_and_address() {
        let r = json!({"balance":50000,"per_subaddress":[{"account_index":0,"address":"my-address","balance":2100000000000i64},{"account_index":1,"address":"other","balance":100}]});
        assert_eq!(monero_balance(&r, "my-address").unwrap(), D::new(21, 1));
        assert!(monero_balance(&r, "other").is_err());
        assert!(monero_balance(&r, "unknown").is_err());
        let mut xmr = super::super::tests::XMR.parse::<monero::Address>().unwrap();
        xmr.network = monero::Network::Testnet;
        let test = xmr.to_string();
        let r = json!({"per_subaddress":[{"account_index":0,"address":test,"balance":4200000000000i64}]});
        assert_eq!(monero_balance(&r, &test).unwrap(), D::new(42, 1));
        assert!(monero_balance(&r, super::super::tests::XMR).is_err());
    }
    #[test]
    #[ignore = "public addresses only. Does not connect to any private wallet"]
    fn live_network_balances() -> Result<()> {
        let p = prices();
        ensure!(
            p.contains_key("BTC") && p.contains_key("USDT") && p.contains_key("XMR"),
            "missing USD prices"
        );
        let cases = [
            ("btc", "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"),
            ("tron", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t"),
            ("ton", "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs"),
            ("zec", "t3aPMe94jMKyrgkbH5SSukimvdMFJ59EFhP"),
            ("eth", "0x000000000000000000000000000000000000dead"),
            ("bsc", "0x000000000000000000000000000000000000dead"),
        ];
        let mut failed = vec![];
        std::thread::scope(|scope| {
            let p = &p;
            let jobs = cases.map(|(id, address)| {
                (
                    id,
                    scope.spawn(move || -> Result<Summary> {
                        fetch(&network_by_id(id)?.validate(address, "", false)?, p)
                    }),
                )
            });
            for (id, job) in jobs {
                match job.join().unwrap() {
                    Ok(result)
                        if !result.holdings.is_empty()
                            && result.total.is_some()
                            && !result.partial =>
                    {
                        println!("{id} verified {} balances", result.holdings.len())
                    }
                    Ok(result) => {
                        println!("{id} incomplete {}", result.holdings.len());
                        failed.push(id);
                    }
                    Err(e) => {
                        println!("{id} {e}");
                        failed.push(id);
                    }
                }
            }
        });
        ensure!(failed.is_empty(), "temporary network failures {failed:?}");
        Ok(())
    }
}
