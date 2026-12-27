//! Read-only holdings. Source subtotals are valuations, never order limits.
use super::{
    key, search,
    swap::{rpc, SPL, SPL22},
    Token, SOL, USDC,
};
use crate::session::Session;
use anyhow::{ensure, Context, Result};
use rust_decimal::Decimal as D;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Summary {
    pub total: Option<D>,
    pub partial: bool,
    pub holdings: Vec<Holding>,
}
pub struct Holding {
    pub name: String,
    pub quantity: String,
    pub usd: Option<D>,
    pub unit_price: Option<D>,
    pub id: String,
}

fn decimal(v: &Value) -> Option<D> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    s.parse().ok()
}
fn exchange(v: &Value) -> Result<Summary> {
    let total = decimal(&v["totalBal"]).context("OKX 估值暂不可用")?;
    let mut holdings = vec![];
    for (key, name) in [
        ("funding", "资金账户"),
        ("trading", "交易账户"),
        ("earn", "赚币"),
        ("classic", "经典账户"),
    ] {
        if let Some(usd) = decimal(&v["details"][key]) {
            holdings.push(Holding {
                name: name.into(),
                quantity: String::new(),
                usd: Some(usd),
                unit_price: None,
                id: String::new(),
            });
        }
    }
    // totalBal already includes each sub-account. Never add equity or cash a second time.
    Ok(Summary {
        total: Some(total),
        partial: false,
        holdings,
    })
}
pub fn okx(session: &Session) -> Result<Summary> {
    ensure!(session.mode == 3, "仅汇总 OKX 实盘");
    exchange(&session.call("/api/v5/asset/asset-valuation?ccy=USD", None)?[0])
}

pub(super) struct TestWallet {
    pub balances: BTreeMap<String, D>,
    pub partial: bool,
}
pub(super) fn test_wallet(net: &str, owner: &str) -> Result<TestWallet> {
    let (url, genesis) = match net {
        "sol-dev" => (
            "https://api.devnet.solana.com",
            "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG",
        ),
        "sol-test" => (
            "https://api.testnet.solana.com",
            "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY",
        ),
        _ => anyhow::bail!("不支持的网络"),
    };
    let agent = super::agent();
    let call = |method: &str, params: Value| -> Result<Value> {
        ensure!(
            matches!(
                method,
                "getGenesisHash" | "getBalance" | "getTokenAccountsByOwner"
            ),
            "仅允许只读查询"
        );
        let v = super::read_json(
            agent.post(url),
            Some(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})),
        )?;
        ensure!(
            v["id"] == 1 && v["error"].is_null() && !v["result"].is_null(),
            "Solana 查询失败"
        );
        Ok(v["result"].clone())
    };
    ensure!(
        call("getGenesisHash", json!([]))? == genesis,
        "网络编号不匹配"
    );
    // An empty key cannot collide with an SPL mint, including wrapped SOL.
    let wallet = Wallet::load_from(owner, "", call);
    ensure!(wallet.read, "Solana 查询失败");
    Ok(TestWallet {
        partial: wallet.partial,
        balances: wallet
            .mints
            .into_iter()
            .map(|(k, v)| (k, v.display))
            .collect(),
    })
}

#[derive(Default)]
struct Units {
    raw: u64,
    dp: u32,
    display: D,
}
#[derive(Default)]
struct Wallet {
    mints: BTreeMap<String, Units>,
    partial: bool,
    read: bool,
}
impl Wallet {
    fn program(&mut self, owner: &str, program: &str, v: &Value) -> Result<()> {
        for row in v["value"].as_array().context("代币账户读取失败")? {
            let account = &row["account"];
            let info = &account["data"]["parsed"]["info"];
            let mint = info["mint"].as_str().context("缺少合约")?;
            key(mint)?;
            ensure!(
                account["owner"] == program && info["owner"] == owner,
                "代币账户不匹配"
            );
            let token = &info["tokenAmount"];
            let n = token["amount"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .context("余额异常")?;
            if n == 0 {
                continue;
            }
            let dp = token["decimals"]
                .as_u64()
                .filter(|v| *v <= 18)
                .context("精度异常")? as u32;
            let u = self.mints.entry(mint.into()).or_insert(Units {
                dp,
                ..Default::default()
            });
            ensure!(u.dp == dp, "精度异常");
            let displayed = decimal(&token["uiAmountString"])
                .filter(|v| *v >= D::ZERO)
                .context("余额异常")?;
            u.raw = u.raw.checked_add(n).context("余额异常")?;
            u.display = u.display.checked_add(displayed).context("余额异常")?;
        }
        self.read = true;
        Ok(())
    }
    fn load(owner: &str) -> Self {
        Self::load_from(owner, SOL, rpc)
    }
    fn load_from(
        owner: &str,
        native_key: &str,
        rpc: impl Fn(&str, Value) -> Result<Value>,
    ) -> Self {
        let mut w = Self::default();
        if key(owner).is_err() {
            w.partial = true;
            return w;
        }
        if let Some(sol) = rpc("getBalance", json!([owner,{"commitment":"confirmed"}]))
            .ok()
            .and_then(|v| v["value"].as_u64())
        {
            w.read = true;
            w.mints.insert(
                native_key.into(),
                Units {
                    dp: 9,
                    raw: sol,
                    display: D::from_i128_with_scale(sol as i128, 9),
                },
            );
        } else {
            w.partial = true
        }
        for program in [SPL, SPL22] {
            let r = rpc(
                "getTokenAccountsByOwner",
                json!([owner,{"programId":program},{"encoding":"jsonParsed","commitment":"confirmed"}]),
            );
            if r.and_then(|v| w.program(owner, program, &v)).is_err() {
                w.partial = true;
            }
        }
        w
    }
    fn value(self, prices: &BTreeMap<String, Value>) -> Summary {
        let mut out = Summary {
            partial: self.partial,
            ..Default::default()
        };
        if self.read && self.mints.is_empty() && !self.partial {
            out.total = Some(D::ZERO)
        }
        for (mint, u) in self.mints {
            let meta = prices.get(&mint).unwrap_or(&Value::Null);
            let token = Token::from_json(meta, false);
            let known = match mint.as_str() {
                SOL => Some("SOL".to_owned()),
                USDC => Some("USDC".to_owned()),
                _ => token
                    .filter(|t| !t.suspect && (t.stock || t.verified))
                    .map(|t| t.symbol),
            };
            let price = decimal(&meta["usdPrice"]).filter(|v| {
                *v > D::ZERO && known.is_some() && meta["id"] == mint && meta["decimals"] == u.dp
            });
            // Jupiter prices the raw mint unit. RPC uiAmountString already incorporates Token-2022 multipliers.
            let value = if u.raw == 0 {
                Some(D::ZERO)
            } else {
                price.and_then(|p| p.checked_mul(D::from_i128_with_scale(u.raw as i128, u.dp)))
            };
            if let Some(v) = value.and_then(|x| out.total.unwrap_or_default().checked_add(x)) {
                out.total = Some(v);
            } else {
                out.partial = true;
            }
            out.holdings.push(Holding {
                name: known.unwrap_or_else(|| "未验证代币".into()),
                quantity: u.display.normalize().to_string(),
                usd: value,
                unit_price: price,
                id: mint,
            });
        }
        if out.partial && out.total == Some(D::ZERO) {
            out.total = None;
        }
        out.holdings.sort_by_key(|r| std::cmp::Reverse(r.usd));
        out
    }
}
pub fn wallets(owners: &[String]) -> Vec<Summary> {
    let wallets = owners.iter().map(|s| Wallet::load(s)).collect::<Vec<_>>();
    value_wallets(wallets)
}
fn value_wallets(wallets: Vec<Wallet>) -> Vec<Summary> {
    let mut mints = wallets
        .iter()
        .flat_map(|w| w.mints.keys().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    mints.sort_by_key(|id| !matches!(id.as_str(), SOL | USDC));
    let mut prices = BTreeMap::new();
    for batch in mints.chunks(50).take(4) {
        if let Ok(Value::Array(rows)) = search(&batch.join(",")) {
            for row in rows {
                if let Some(id) = row["id"].as_str().filter(|s| batch.iter().any(|m| m == s)) {
                    prices.insert(id.to_owned(), row);
                }
            }
        }
    }
    wallets.into_iter().map(|w| w.value(&prices)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Solana RPC read-only checks against a fresh random public address"]
    fn live_wallet_and_prices() -> Result<()> {
        let mut random = [0u8; 32];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut random).unwrap();
        let account = bs58::encode(random).into_string();
        let snapshot = wallets(&[account]).pop().context("缺少余额")?;
        ensure!(
            !snapshot.partial && snapshot.total == Some(D::ZERO),
            "未能确认空钱包余额"
        );
        let mut w = Wallet {
            read: true,
            ..Default::default()
        };
        for (id, dp) in [(SOL, 9), (USDC, 6)] {
            w.mints.insert(
                id.into(),
                Units {
                    raw: 10u64.pow(dp),
                    display: D::ONE,
                    dp,
                },
            );
        }
        let result = value_wallets(vec![w]).pop().unwrap();
        ensure!(
            !result.partial
                && result.holdings.len() == 2
                && result.total.is_some_and(|v| v > D::ZERO),
            "未能校验价格"
        );
        Ok(())
    }
    #[test]
    fn trading_and_funding_are_breakdowns_not_additional_balances() {
        let r = exchange(&json!({"totalBal":"100.12","details":{"trading":"95","funding":"5.12"}}))
            .unwrap();
        assert_eq!(r.total, Some(D::new(10012, 2)));
        assert_eq!(r.holdings.len(), 2);
        assert!(exchange(&json!({"details":{}})).is_err());
    }
    #[test]
    fn merges_accounts_by_mint_preserves_display_amounts_and_excludes_unknown() {
        let mut w = Wallet::default();
        let row = |mint: &str| {
            json!({"account":{"owner":SPL,"data":{"parsed":{"info":{
                "owner":SOL,"mint":mint,"tokenAmount":{"amount":"2000000","decimals":6,"uiAmountString":"2"}
            }}}}})
        };
        w.program(
            SOL,
            SPL,
            &json!({"value":[row(USDC),row(USDC),row(super::super::STOCKS[0].1)]}),
        )
        .unwrap();
        let r = w.value(&BTreeMap::from([(
            USDC.into(),
            json!({"id":USDC,"decimals":6,"usdPrice":1.0}),
        )]));
        assert!(r.partial);
        assert_eq!(r.total, Some(D::from(4)));
        assert_eq!(r.holdings[0].quantity, "4");
        assert_eq!(r.holdings[1].usd, None);
        assert_eq!(
            Wallet {
                partial: true,
                ..Default::default()
            }
            .value(&BTreeMap::new())
            .total,
            None
        );
    }
}
