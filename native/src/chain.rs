//! Solana mainnet is intentionally separate from exchange instruments and paper balances.
pub(crate) mod multi;
pub(crate) mod networks;
pub(crate) mod portfolio;
pub(crate) mod swap;
pub(crate) mod vault;
pub(crate) mod wallet;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{collections::HashSet, io::Read, time::Duration};

pub const USDC: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
pub const SOL: &str = "So11111111111111111111111111111111111111112";
const TOKENS: &str = "https://api.jup.ag/tokens/v2";
const RPC: &str = "https://api.mainnet-beta.solana.com";
// Issuer's Solana deployments, https://api.xstocks.fi/api/v2/public/assets/{symbol}.
// Pin identity at build time and re-check deployment and trading halts on each quote.
const STOCKS: &[(&str, &str)] = &[
    ("AAPLx", "XsbEhLAtcf6HdfpFZ5xEMdqW8nfAvcsP5bdudRLJzJp"),
    ("NVDAx", "Xsc9qvGR1efVDFGLrVsmkzv3qi45LTBjeUKSPmx9qEh"),
    ("TSLAx", "XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB"),
    ("MSFTx", "XspzcW1PRtgf6Wj92HCiZdjzKCyFekVD8P5Ueh3dRMX"),
    ("GOOGLx", "XsCPL9dNWBMvFtTmwcCA5v3xWPSMEBCszbQdiLLq6aN"),
    ("METAx", "Xsa62P5mvPszXL1krVUnU5ar38bBSVcWAB6fmPCo5Zu"),
    ("AMZNx", "Xs3eBt7uRfJX8QUs4suhyU8p2M6DoUDrJyWBa8LLZsg"),
    ("SPYx", "XsoCS1TfEyfFhfvj8EtZ528L3CaKBDBRqRapnBbDF2W"),
    ("QQQx", "Xs8S1uUs1zvS2p7iwtsG3b6fkhpvmwz4GYU3gWAmWHZ"),
    ("COINx", "Xs7ZdzSHLU9ftNJsii5fCeJhoRWSC32SQGzGQtePxNu"),
    ("MSTRx", "XsP7xzNPvEHS1m6qfanPUGjNmdnmsLKEoNAnHjdxxyZ"),
    ("AMDx", "XsXcJ6GZ9kVnjqGsjBnktRcuwMBmvKWh8S93RefZ1rF"),
    ("NFLXx", "XsEH7wWfJJu2ZT3UCFeVfALnVA6CP5ur7Ee11KmzVpL"),
    ("PLTRx", "XsoBhf2ufR8fTyNSjqfU71DYGaE6Z3SUGAidpzriAA4"),
    ("HOODx", "XsvNBAYkrDRNhA7wPHQfX3ZUXZyZLdnCQDfHZ56bzpg"),
    ("AVGOx", "XsgSaSvNSqLTtFuyWPBhK9196Xb9Bbdyjj4fH3cPJGo"),
    ("INTCx", "XshPgPdXFRWB8tP1j82rebb2Q9rPgGX37RuqzohmArM"),
    ("TSMx", "XsafvsGtzFqqHgTnA3aPC83EAMkacU5mcGtcSayhpVV"),
    ("BABAx", "XsJBX1kSf58ymLVKFSm2MkbLtsPiVRMWTvkvF7TSiVT"),
    ("GLDx", "Xsv9hRk1z5ystj9MhnA7Lq4vjSsLwzL2nxrwmwtD3re"),
];

// Pin both sides of an exchange shortcut. Never infer a cash instrument from
// user-entered symbols or untrusted token metadata.
const EXCHANGE_COINS: &[(&str, &str)] = &[
    ("SOL", SOL),
    ("JUP", "JUPyiwrYJFskUPiHa7hkeR8VUtAeFoSYbKedZNsDvCN"),
    ("BONK", "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263"),
    ("WIF", "EKpQGSJtjMFqKZ9KQanSqYXRcF8fBopzLHYxdM65zcjm"),
    ("PYTH", "HZ1JovNiVvGrGNiiYvEozEVgZ58xaU3RKwX8eACQBCt3"),
    ("RAY", "4k3Dyjzvzp8eMZWUXbBCjEvwSkkk59S5iCNLY3QrkX6R"),
    ("JTO", "jtojtomepa8beP8AuQc6eXt5FriJwfFMwQx2v2f9mCL"),
];
pub fn cash_coin(base: &str) -> bool {
    EXCHANGE_COINS.iter().any(|(s, _)| *s == base)
}
impl Token {
    pub fn exchange_pair(&self) -> Option<String> {
        if self.suspect {
            return None;
        }
        if let Some((symbol, _)) = STOCKS.iter().find(|(_, m)| *m == self.mint) {
            return Some(format!("X{}-USDT", symbol.strip_suffix('x')?));
        }
        let (symbol, _) = EXCHANGE_COINS.iter().find(|(_, m)| *m == self.mint)?;
        Some(format!("{symbol}-USDT"))
    }
}
pub fn key(s: &str) -> Result<[u8; 32]> {
    ensure!((32..=44).contains(&s.len()), "Solana 地址无效");
    let mut data = [0; 32];
    ensure!(
        bs58::decode(s).onto(&mut data[..]).ok() == Some(32) && data != [0; 32],
        "Solana 地址无效"
    );
    Ok(data)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .redirects(0)
        .user_agent(concat!("OKX-AI-Agent/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn response(result: Result<ureq::Response, ureq::Error>) -> Result<Value> {
    let r = match result {
        Ok(r) if r.status() == 200 => r,
        Err(ureq::Error::Status(429, _)) => bail!("链上接口限流，请稍后重试"),
        Err(ureq::Error::Status(401 | 403 | 451, _)) => {
            bail!("链上服务拒绝访问，请检查地区与访问权限")
        }
        Err(ureq::Error::Status(400 | 404, _)) => bail!("暂无兑换路径或合约不可用"),
        _ => bail!("链上服务暂时不可用，请检查网络"),
    };
    let mut bytes = Vec::new();
    r.into_reader()
        .take(1_048_577)
        .read_to_end(&mut bytes)
        .context("链上数据读取失败")?;
    ensure!(bytes.len() <= 1_048_576, "链上数据过大");
    serde_json::from_slice(&bytes).context("链上服务返回格式异常")
}
// Only idempotent reads. A signed transaction must never use this path.
fn read_json(request: ureq::Request, body: Option<&Value>) -> Result<Value> {
    let result = match body {
        Some(json) => request.clone().send_json(json),
        None => request.clone().call(),
    };
    if matches!(
        result,
        Err(ureq::Error::Transport(_) | ureq::Error::Status(502..=504, _))
    ) {
        drop(result);
        std::thread::sleep(Duration::from_millis(650));
        return response(match body {
            Some(json) => request.send_json(json),
            None => request.call(),
        });
    }
    response(result)
}
fn get(url: &str) -> Result<Value> {
    read_json(agent().get(url), None)
}

#[derive(Clone, Debug)]
pub struct Token {
    pub mint: String,
    pub scale: Option<rust_decimal::Decimal>,
    pub symbol: String,
    pub decimals: u32,
    pub price: f64,
    pub program: String,
    pub icon: Option<String>,
    pub change: Option<f64>,
    pub cap: Option<f64>,
    pub liquidity: Option<f64>,
    pub stock: bool,
    pub boost: bool,
    pub verified: bool,
    pub suspect: bool,
}

fn ticker(s: &str) -> bool {
    (1..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".$-_".contains(&b))
}
impl Token {
    fn from_json(t: &Value, boost: bool) -> Option<Self> {
        let mint = t["id"].as_str()?;
        key(mint).ok()?;
        if mint == USDC {
            return None;
        }
        let sym = t["symbol"].as_str()?;
        let stock = STOCKS.iter().find(|(_, a)| *a == mint).map(|s| s.0);
        let decimals = u32::try_from(t["decimals"].as_u64()?).ok()?;
        let price = t["usdPrice"].as_f64()?;
        if !(price > 0.0 && price.is_finite()) || decimals > 18 {
            return None;
        }
        // Never display a lookalike of the settlement asset or a pinned symbol as genuine.
        let collision = (sym.eq_ignore_ascii_case("SOL") && mint != SOL)
            || sym.eq_ignore_ascii_case("USDC")
            || STOCKS
                .iter()
                .chain(EXCHANGE_COINS.iter())
                .any(|(s, a)| sym.eq_ignore_ascii_case(s) != (mint == *a));
        let valid = ticker(sym);
        let symbol = stock.unwrap_or(if mint == SOL {
            "SOL"
        } else if valid {
            sym
        } else {
            "Token"
        });
        Some(Self {
            scale: None,
            icon: t["icon"].as_str().and_then(icon_url),
            program: t["tokenProgram"].as_str()?.to_owned(),
            mint: mint.to_owned(),
            symbol: symbol.to_owned(),
            decimals,
            price,
            change: t["stats24h"]["priceChange"].as_f64(),
            cap: t["mcap"].as_f64().filter(|n| *n > 0.),
            liquidity: t["liquidity"].as_f64().filter(|n| *n > 0.),
            stock: stock.is_some(),
            boost,
            verified: t["isVerified"] == true,
            suspect: collision
                || t["audit"]["isSus"] == true
                || stock.is_some_and(|s| s != sym)
                || (mint == SOL && decimals != 9),
        })
    }
    fn issuer(&self, v: &Value) -> Result<()> {
        ensure!(
            v["symbol"] == self.symbol
                && v["deployments"].as_array().is_some_and(|list| list
                    .iter()
                    .any(|d| d["network"] == "Solana" && d["address"] == self.mint)),
            "发行方合约校验失败"
        );
        ensure!(
            v["isTradingHalted"] == false && v["trading"]["isTradingHalted"] == false,
            "发行方暂停交易或状态未知"
        );
        Ok(())
    }
    fn check(&self) -> Result<()> {
        ensure!(!self.suspect, "疑似仿冒或高风险代币，已禁止交易");
        if self.stock {
            let v = get(&format!(
                "https://api.xstocks.fi/api/v2/public/assets/{}",
                self.symbol
            ))
            .context("无法核对发行方合约，请稍后重试")?;
            self.issuer(&v)?;
        }
        Ok(())
    }
}

fn search(query: &str) -> Result<Value> {
    read_json(
        agent()
            .get(&format!("{TOKENS}/search"))
            .query("query", query),
        None,
    )
}
fn boosts() -> Result<Vec<String>> {
    let data = get("https://api.dexscreener.com/token-boosts/top/v1")?;
    Ok(data
        .as_array()
        .context("Boost 数据不可用")?
        .iter()
        .filter(|v| v["chainId"] == "solana")
        .filter_map(|v| v["tokenAddress"].as_str())
        .filter(|s| key(s).is_ok())
        .take(24)
        .map(String::from)
        .collect())
}

#[derive(Default)]
pub struct Market {
    pub items: Vec<Token>,
    pub partial: bool,
}
impl Market {
    fn add(&mut self, data: &Value, allowed: &[String], boosted: &[String]) -> Result<()> {
        let rows = data.as_array().context("代币数据格式异常")?;
        for t in rows.iter().take(100) {
            let Some(id) = t["id"].as_str() else { continue };
            if (!allowed.is_empty() && !allowed.iter().any(|a| a == id))
                || self.items.iter().any(|t| t.mint == id)
            {
                continue;
            }
            if let Some(token) = Token::from_json(t, boosted.iter().any(|m| m == id)) {
                self.items.push(token)
            }
        }
        Ok(())
    }
    pub fn fetch(q: &str) -> Result<Self> {
        let mut out = Self::default();
        if !q.is_empty() {
            ensure!(
                q.len() <= 64 && !q.contains(',') && !q.chars().any(char::is_control),
                "请输入单个名称或 Solana 合约地址"
            );
            let stock = STOCKS.iter().find(|(s, _)| {
                s.eq_ignore_ascii_case(q) || s[..s.len() - 1].eq_ignore_ascii_case(q)
            });
            let term = stock.map_or(q, |s| s.1);
            let exact = if term.len() >= 32 {
                key(term)?;
                vec![term.to_owned()]
            } else {
                vec![]
            };
            out.add(&search(term)?, &exact, &[])?;
        } else {
            let hot = get(&format!("{TOKENS}/toptrending/24h?limit=20"));
            let boosted = boosts().unwrap_or_else(|_| {
                out.partial = true;
                vec![]
            });
            let mut ids = vec![SOL.to_string()];
            ids.extend(STOCKS.iter().map(|s| s.1.to_owned()));
            ids.extend(boosted.iter().cloned());
            let batch = search(&ids.join(","));
            // A missing provider cannot turn a different token into a stock or a paid listing.
            let mut first = Market::default();
            match hot {
                Ok(v) => first.add(&v, &[], &boosted)?,
                Err(_) => out.partial = true,
            }
            match batch {
                Ok(v) => out.add(&v, &ids, &boosted)?,
                Err(e) if first.items.is_empty() => return Err(e),
                Err(_) => out.partial = true,
            }
            let in_batch: HashSet<_> = out.items.iter().map(|t| t.mint.clone()).collect();
            first.items.retain(|t| !in_batch.contains(&t.mint));
            out.items
                .sort_by_key(|t| ids.iter().position(|id| id == &t.mint));
            // Interleave the three groups, keeping each separate tab stable.
            let mut groups = [
                first.items.into_iter(),
                out.items
                    .extract_if(.., |t| t.stock)
                    .collect::<Vec<_>>()
                    .into_iter(),
                out.items.into_iter(),
            ];
            out.items = std::iter::from_fn(|| {
                let next = groups
                    .iter_mut()
                    .filter_map(Iterator::next)
                    .collect::<Vec<_>>();
                (!next.is_empty()).then_some(next)
            })
            .flatten()
            .collect();
        }
        Ok(out)
    }
}

pub fn balance(owner: &str, mint: &str) -> Result<u64> {
    key(owner)?;
    key(mint)?;
    let payload = if mint == SOL {
        json!({"jsonrpc":"2.0","id":1,"method":"getBalance","params":[owner,{"commitment":"confirmed"}]})
    } else {
        json!({"jsonrpc":"2.0","id":1,"method":"getTokenAccountsByOwner","params":[owner,{"mint":mint},{"encoding":"jsonParsed","commitment":"confirmed"}]})
    };
    let v = response(agent().post(RPC).send_json(payload))?;
    let val = &v["result"]["value"];
    if mint == SOL {
        return val.as_u64().context("余额暂不可用");
    }
    let mut sum = 0u64;
    for row in val.as_array().context("余额暂不可用")? {
        let i = &row["account"]["data"]["parsed"]["info"];
        if i["owner"] != owner || i["mint"] != mint || i["state"] != "initialized" {
            continue;
        }
        let n = i["tokenAmount"]["amount"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .context("余额暂不可用")?;
        sum = sum.checked_add(n).ok_or_else(|| anyhow!("余额异常"))?;
    }
    Ok(sum)
}

fn icon_url(s: &str) -> Option<String> {
    let id = s
        .strip_prefix("https://static.datapi.jup.ag/token-icons/")?
        .strip_suffix(".webp")?;
    (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_owned())
}

// Small bounded, public thumbnails only. Never follow token-provided URLs to other hosts.
pub fn icons(tokens: &[Token]) -> std::sync::mpsc::Receiver<(String, Vec<u8>)> {
    let ids: Vec<_> = tokens
        .iter()
        .filter_map(|t| Some((t.mint.clone(), t.icon.clone()?)))
        .take(60)
        .collect();
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    std::thread::spawn(move || {
        let client = agent();
        for (mint, url) in ids {
            let bytes = thumbnail(&client, &url).unwrap_or_default();
            if tx.send((mint, bytes)).is_err() {
                return;
            }
        }
    });
    rx
}
fn thumbnail(client: &ureq::Agent, url: &str) -> Result<Vec<u8>> {
    let r = client.get(url).timeout(Duration::from_secs(4)).call()?;
    ensure!(r.status() == 200);
    let mut buf = Vec::new();
    r.into_reader().take(131073).read_to_end(&mut buf)?;
    ensure!(buf.len() <= 131072);
    let mut dec = image_webp::WebPDecoder::new(std::io::Cursor::new(&buf))?;
    let (w, h) = dec.dimensions();
    ensure!(!dec.is_animated() && (1..=512).contains(&w) && (1..=512).contains(&h));
    dec.set_memory_limit(4 * 1024 * 1024);
    let channels = if dec.has_alpha() { 4 } else { 3 };
    let mut data = vec![0; w as usize * h as usize * channels];
    dec.read_image(&mut data)?;
    let mut rgba = vec![255; 64 * 64 * 4];
    for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = i % 64 * w as usize / 64;
        let y = i / 64 * h as usize / 64;
        let at = (y * w as usize + x) * channels;
        pixel[..channels].copy_from_slice(&data[at..at + channels]);
    }
    Ok(rgba)
}

#[cfg(test)]
pub fn samples() -> Vec<Token> {
    let token = |symbol: &str, mint: &str, price: f64, pct: f64, dp: u32| {
        let mut token = Token::from_json(
            &json!({
                "id":mint,"symbol":symbol,"decimals":dp,"usdPrice":price,"mcap":53450000.,
                "tokenProgram":swap::SPL22,"liquidity":1170000.,"stats24h":{"priceChange":pct}
            }),
            symbol == "HELP",
        )
        .unwrap();
        token.scale = Some(rust_decimal::Decimal::ONE);
        token
    };
    let mut out = vec![
        token("SOL", SOL, 59.18, 1.27, 9),
        token(
            "HELP",
            &bs58::encode([5; 32]).into_string(),
            0.0014615,
            -3.87,
            6,
        ),
    ];
    for ((symbol, mint), (price, pct)) in STOCKS[..6].iter().zip([
        (344.01, 1.22),
        (141.0, -0.57),
        (390.4, -1.6),
        (461.2, 2.87),
        (201.5, -1.44),
        (695.29, 0.88),
    ]) {
        out.push(token(symbol, mint, price, pct, 8));
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ticker_never_confers_identity() {
        let mut v =
            json!({"id":SOL,"symbol":"AAPLx","tokenProgram":swap::SPL,"usdPrice":200,"decimals":9});
        let t = Token::from_json(&v, true).unwrap();
        assert!(!t.stock && t.suspect);
        assert_eq!(t.exchange_pair(), None);
        let mut wrong = samples()[1].clone();
        wrong.symbol = "SOL".into();
        assert_eq!(wrong.exchange_pair(), None);
        assert_eq!(samples()[0].exchange_pair().as_deref(), Some("SOL-USDT"));
        assert_eq!(samples()[2].exchange_pair().as_deref(), Some("XAAPL-USDT"));
        assert!(swap::Intent::new(&t, false, "10", "").is_err());
        v["id"] = json!(STOCKS[0].1);
        let stock = Token::from_json(&v, false).unwrap();
        assert!(stock.stock);
        let mut issuer = json!({"symbol":"AAPLx","isTradingHalted":false,"trading":{"isTradingHalted":false},"deployments":[{"network":"Solana","address":STOCKS[0].1}]});
        stock.issuer(&issuer).unwrap();
        issuer["trading"]["isTradingHalted"] = json!(true);
        assert!(stock.issuer(&issuer).is_err());
        issuer["trading"]["isTradingHalted"] = json!(false);
        issuer["deployments"][0]["network"] = json!("Ethereum");
        assert!(stock.issuer(&issuer).is_err());
        for (_, m) in STOCKS {
            key(m).unwrap();
        }
        assert!(key("11111111111111111111111111111111").is_err());
        assert!(icon_url("http://127.0.0.1/a.webp").is_none());
        assert!(icon_url("https://static.datapi.jup.ag/token-icons/../a.webp").is_none());
    }
    #[test]
    #[ignore = "read-only public market and quote services"]
    fn live_market_and_quotes() -> Result<()> {
        let market = Market::fetch("")?;
        let stock = market.items.iter().filter(|t| t.stock).count();
        let boosts = market.items.iter().filter(|t| t.boost).count();
        println!(
            "{} markets, {stock} xStocks, {boosts} boosts",
            market.items.len()
        );
        ensure!(stock > 0 && market.items.len() > stock);
        let t = market
            .items
            .iter()
            .find(|t| t.symbol == "AAPLx")
            .context("AAPLx missing")?;
        let mut stock_token = t.clone();
        stock_token.scale = Some(swap::mint_scale(t)?);
        let t = &stock_token;
        let icon = thumbnail(&agent(), t.icon.as_deref().context("AAPLx icon missing")?)?;
        ensure!(icon.len() == 64 * 64 * 4);
        for sell in [false, true] {
            std::thread::sleep(Duration::from_millis(2300));
            let quote = swap::quote(
                t,
                swap::Intent::new(t, sell, if sell { "0.01" } else { "10" }, "")?,
            )?;
            ensure!(quote.minimum > 0 && quote.tx.is_empty());
            println!(
                "{} > {} minimum {}",
                quote.intent.input, quote.intent.output, quote.minimum
            );
        }
        Ok(())
    }
}
