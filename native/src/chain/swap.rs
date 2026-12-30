//! Build only an exact-input Jupiter swap. Never sign here, never auto-resend.
use super::{agent, key, response, Token, RPC, SOL, USDC};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rust_decimal::{prelude::ToPrimitive, Decimal};
use serde_json::{json, Value};
use solana_message::{v0, AccountMeta, Address, AddressLookupTableAccount, Hash, Instruction};
use std::time::Instant;

pub(super) const SPL: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
pub(super) const SPL22: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";
const ATA: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const JUP: &str = "JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4";
const BUDGET: &str = "ComputeBudget111111111111111111111111111111";
pub(crate) const SLIPPAGE: u64 = 50;
pub(crate) const TTL: u64 = 45;
const FEE: u64 = 19_000; // 1 signature + 1.4M CU at 10,000 micro-lamports/CU.

// SPL Token-2022 scaled UI amounts change at corporate actions. The user enters
// display units, whereas Solana and the route instruction use unscaled integers.
pub(super) fn read_scale(t: &Token, v: &Value, now: i64) -> Result<Decimal> {
    let data = &v["data"]["parsed"];
    let info = &data["info"];
    ensure!(
        v["owner"] == t.program
            && data["type"] == "mint"
            && info["isInitialized"] == true
            && info["decimals"] == t.decimals,
        "链上合约或精度不匹配"
    );
    let Some(s) = info["extensions"]
        .as_array()
        .and_then(|l| l.iter().find(|x| x["extension"] == "scaledUiAmountConfig"))
        .map(|x| &x["state"])
    else {
        ensure!(!t.stock, "无法核对代币换算比例，请刷新");
        return Ok(Decimal::ONE);
    };
    let stamp = s["newMultiplierEffectiveTimestamp"]
        .as_i64()
        .context("无法核对代币换算比例，请刷新")?;
    // Includes the full quote lifetime on the approach to an activation.
    ensure!(
        stamp <= 0 || stamp.abs_diff(now) > 900 + TTL,
        "代币换算比例调整中，请稍后再试"
    );
    let field = if stamp <= now {
        "newMultiplier"
    } else {
        "multiplier"
    };
    let scale = s[field]
        .as_str()
        .and_then(|s| Decimal::from_str_exact(s).ok())
        .filter(|v| *v > Decimal::ZERO && *v <= Decimal::from(1_000_000))
        .context("无法核对代币换算比例，请刷新")?;
    Ok(scale)
}
pub fn mint_scale(t: &Token) -> Result<Decimal> {
    let v = rpc(
        "getAccountInfo",
        json!([t.mint,{"encoding":"jsonParsed","commitment":"confirmed"}]),
    )?;
    read_scale(t, &v["value"], crate::book::now())
}
pub(super) fn scaled(n: u64, dp: u32, scale: Decimal) -> String {
    Decimal::from_i128_with_scale(n as i128, dp)
        .checked_mul(scale)
        .map(|v| v.trunc_with_scale(dp).normalize().to_string())
        .unwrap_or_else(|| "—".into())
}
pub fn display(t: &Token, n: u64, usdc: bool) -> String {
    if usdc {
        return amount(n, 6);
    }
    t.scale
        .map_or_else(|| "—".into(), |s| scaled(n, t.decimals, s))
}

pub fn units(text: &str, decimals: u32) -> Result<u64> {
    let s = text.trim();
    ensure!(
        s.len() <= 42
            && decimals <= 18
            && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && s.bytes().filter(|b| *b == b'.').count() <= 1,
        "请输入有效数量"
    );
    let n = Decimal::from_str_exact(s).context("请输入有效数量")?;
    ensure!(
        n > Decimal::ZERO && n.normalize().scale() <= decimals,
        "数量过小或小数位数超限"
    );
    n.checked_mul(Decimal::from(10u64.pow(decimals)))
        .and_then(|v| v.to_u64())
        .context("数量超出范围")
}
pub fn amount(n: u64, decimals: u32) -> String {
    Decimal::from_i128_with_scale(n as i128, decimals)
        .normalize()
        .to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Intent {
    pub input: String,
    pub output: String,
    pub pay: u64,
    pub scale: Decimal,
    pub owner: String,
}
impl Intent {
    pub fn new(t: &Token, sell: bool, text: &str, owner: &str) -> Result<Self> {
        ensure!(
            !t.suspect && t.mint != USDC && matches!(t.program.as_str(), SPL | SPL22),
            "高风险或不支持的代币"
        );
        if !owner.is_empty() {
            key(owner)?;
        }
        let scale = t.scale.context("无法核对代币换算比例，请刷新")?;
        let display_input = units(text, if sell { t.decimals } else { 6 })?;
        let pay = if sell {
            Decimal::from(display_input)
                .checked_div(scale)
                .and_then(|n| n.trunc().to_u64())
                .filter(|n| *n > 0)
                .context("数量过小或小数位数超限")?
        } else {
            display_input
        };
        Ok(Self {
            input: if sell { t.mint.clone() } else { USDC.into() },
            output: if sell { USDC.into() } else { t.mint.clone() },
            pay,
            scale,
            owner: owner.to_owned(),
        })
    }
}

#[derive(Clone)]
pub struct Quote {
    pub intent: Intent,
    pub receive: u64,
    pub minimum: u64,
    pub impact: Option<f64>,
    pub tx: Vec<u8>,
    pub sol_debit: Option<u64>,
    pub at: Instant,
}
impl Quote {
    pub fn seconds(&self) -> u64 {
        TTL.saturating_sub(self.at.elapsed().as_secs())
    }
    pub fn verify(&self, signed: Vec<u8>) -> Result<Signed> {
        ensure!(self.seconds() > 0, "报价已过期，请重新报价");
        ensure!(
            self.tx.len() > 65
                && signed.len() == self.tx.len()
                && signed[0] == 1
                && signed[65..] == self.tx[65..],
            "钱包返回了不同的交易，已拦截"
        );
        ring::signature::UnparsedPublicKey::new(
            &ring::signature::ED25519,
            key(&self.intent.owner)?,
        )
        .verify(&signed[65..], &signed[1..65])
        .map_err(|_| anyhow::anyhow!("钱包签名校验失败"))?;
        Ok(Signed {
            signature: bs58::encode(&signed[1..65]).into_string(),
            bytes: signed,
            at: self.at,
        })
    }
}
pub struct Signed {
    pub signature: String,
    bytes: Vec<u8>,
    at: Instant,
}
impl Signed {
    pub fn submit(self) -> Result<bool> {
        ensure!(self.at.elapsed().as_secs() < TTL, "报价已过期，未提交");
        let params = json!([B64.encode(&self.bytes),{"encoding":"base64","skipPreflight":false,"preflightCommitment":"confirmed","maxRetries":0}]);
        let v = response(agent().post(RPC).send_json(
            json!({"jsonrpc":"2.0","id":1,"method":"sendTransaction","params":params}),
        ))?;
        if matches!(v["error"]["code"].as_i64(), Some(-32002 | -32003)) {
            return Ok(false);
        }
        ensure!(
            v["result"] == self.signature,
            "交易回执不匹配，请查链上记录"
        );
        Ok(true)
    }
}
pub fn confirmed(signature: &str) -> Result<Option<bool>> {
    let v = rpc(
        "getSignatureStatuses",
        json!([[signature],{"searchTransactionHistory":true}]),
    )?;
    let state = &v["value"][0];
    Ok(
        if matches!(
            state["confirmationStatus"].as_str(),
            Some("confirmed" | "finalized")
        ) && state.get("err").is_some()
        {
            Some(state["err"].is_null())
        } else {
            None
        },
    )
}
pub(super) fn rpc(method: &str, params: Value) -> Result<Value> {
    ensure!(
        matches!(
            method,
            "getBalance"
                | "getTokenAccountsByOwner"
                | "getAccountInfo"
                | "getMultipleAccounts"
                | "getSignatureStatuses"
                | "simulateTransaction"
        ),
        "仅允许只读查询"
    );
    let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    let v = super::read_json(agent().post(RPC), Some(&body))?;
    ensure!(
        v["error"].is_null() && !v["result"].is_null(),
        "Solana 节点拒绝请求，请核对余额、手续费和有效期"
    );
    Ok(v["result"].clone())
}

fn integer(v: &Value) -> Result<u64> {
    v.as_str()
        .and_then(|s| s.parse().ok())
        .context("报价数量格式异常")
}
fn parse(intent: Intent, v: &Value) -> Result<Quote> {
    ensure!(
        v["inputMint"] == intent.input
            && v["outputMint"] == intent.output
            && v["swapMode"] == "ExactIn"
            && integer(&v["inAmount"])? == intent.pay,
        "报价与当前输入不符"
    );
    let receive = integer(&v["outAmount"])?;
    let minimum = integer(&v["otherAmountThreshold"])?;
    ensure!(
        minimum > 0
            && minimum <= receive
            && v["slippageBps"].as_u64().is_some_and(|s| s <= SLIPPAGE)
            && minimum as u128 >= receive as u128 * (10000 - SLIPPAGE as u128) / 10000,
        "滑点超出限制"
    );
    let impact = v["priceImpactPct"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .map(|n| n * 100.);
    ensure!(
        impact.is_none_or(|n| n.is_finite() && n.abs() <= 10.),
        "价格影响过大，请减小数量"
    );
    // Even if a provider rounds the displayed threshold up, never overstate the on-chain floor.
    let minimum = if intent.owner.is_empty() {
        minimum
    } else {
        (receive as u128 * 9950 / 10000) as u64
    };
    ensure!(minimum > 0, "数量过小或小数位数超限");
    Ok(Quote {
        intent,
        receive,
        minimum,
        impact,
        tx: vec![],
        sol_debit: None,
        at: Instant::now(),
    })
}
pub fn quote(t: &Token, intent: Intent) -> Result<Quote> {
    t.check()?;
    ensure!(mint_scale(t)? == intent.scale, "代币换算比例已变化，请刷新");
    let preview = intent.owner.is_empty();
    let endpoint = if preview { "order" } else { "build" };
    let mut req = agent()
        .get(&format!("https://api.jup.ag/swap/v2/{endpoint}"))
        .query("inputMint", &intent.input)
        .query("outputMint", &intent.output)
        .query("amount", &intent.pay.to_string())
        .query("slippageBps", "50");
    if !preview {
        req = req.query("taker", &intent.owner).query("maxAccounts", "32");
    }
    let v = super::read_json(req, None)?;
    let mut q = parse(intent, &v)?;
    if !preview {
        let accounts = Accounts::new(t, &q.intent)?;
        let tables = lookups(&v)?;
        q.tx = build(&q, &accounts, &v, &tables)?;
        q.sol_debit = Some(simulate(&q, &accounts)?);
    }
    Ok(q)
}

fn addr(s: &str) -> Result<Address> {
    s.parse().map_err(|_| anyhow::anyhow!("交易地址无效"))
}
fn account(owner: Address, mint: Address, program: Address) -> Result<Address> {
    Address::try_find_program_address(
        &[owner.as_ref(), program.as_ref(), mint.as_ref()],
        &addr(ATA)?,
    )
    .map(|a| a.0)
    .context("无法计算代币账户")
}
struct Accounts {
    owner: Address,
    mints: [Address; 2],
    programs: [Address; 2],
    atas: [Address; 2],
}
impl Accounts {
    fn new(t: &Token, i: &Intent) -> Result<Self> {
        let owner = addr(&i.owner)?;
        let mints = [addr(&i.input)?, addr(&i.output)?];
        let spl = addr(SPL)?;
        let token = addr(&t.program)?;
        let programs = if i.input == USDC {
            [spl, token]
        } else {
            [token, spl]
        };
        let atas = [
            account(owner, mints[0], programs[0])?,
            account(owner, mints[1], programs[1])?,
        ];
        Ok(Self {
            owner,
            mints,
            programs,
            atas,
        })
    }
    fn create(&self, i: usize) -> Result<Instruction> {
        Ok(Instruction {
            program_id: addr(ATA)?,
            accounts: vec![
                AccountMeta::new(self.owner, true),
                AccountMeta::new(self.atas[i], false),
                AccountMeta::new_readonly(self.owner, false),
                AccountMeta::new_readonly(self.mints[i], false),
                AccountMeta::new_readonly(Address::default(), false),
                AccountMeta::new_readonly(self.programs[i], false),
            ],
            data: vec![1],
        })
    }
}

// Fetch actual tables from Solana. Do not trust the aggregator's address-to-index mapping.
fn lookups(v: &Value) -> Result<Vec<AddressLookupTableAccount>> {
    let Some(tables) = v["addressesByLookupTableAddress"].as_object() else {
        return Ok(vec![]);
    };
    ensure!(tables.len() <= 16, "兑换路径过长");
    let keys: Vec<_> = tables.keys().map(String::as_str).collect();
    if keys.is_empty() {
        return Ok(vec![]);
    }
    let r = rpc(
        "getMultipleAccounts",
        json!([keys,{"encoding":"base64","commitment":"confirmed"}]),
    )?;
    keys.into_iter()
        .enumerate()
        .map(|(i, k)| {
            let a = &r["value"][i];
            ensure!(
                a["owner"] == "AddressLookupTab1e1111111111111111111111111",
                "地址表无效"
            );
            let data = B64.decode(a["data"][0].as_str().context("地址表缺失")?)?;
            ensure!(
                data.len() >= 56 && (data.len() - 56) % 32 == 0 && (data.len() - 56) / 32 <= 256,
                "地址表长度异常"
            );
            Ok(AddressLookupTableAccount {
                key: addr(k)?,
                addresses: data[56..]
                    .as_chunks::<32>()
                    .0
                    .iter()
                    .copied()
                    .map(Address::new_from_array)
                    .collect(),
            })
        })
        .collect()
}

fn route(q: &Quote, a: &Accounts, v: &Value) -> Result<Instruction> {
    ensure!(v["programId"] == JUP, "仅支持 Jupiter v6 路径");
    let data = B64.decode(v["data"].as_str().context("兑换指令缺失")?)?;
    // Anchor route_v2 and shared_accounts_route_v2, exact input only.
    let (offset, indices) = match data.get(..8) {
        Some([187, 100, 250, 204, 49, 196, 175, 20]) => (8, [0, 1, 2, 3, 4, 5, 6]),
        Some([209, 152, 83, 147, 124, 254, 216, 233]) => (9, [1, 2, 5, 6, 7, 8, 9]),
        _ => bail!("不支持的兑换路径，请重新报价"),
    };
    let args = data.get(offset..offset + 22).context("兑换参数缺失")?;
    ensure!(
        args[..8] == q.intent.pay.to_le_bytes()
            && args[8..16] == q.receive.to_le_bytes()
            && args[16..18] == (SLIPPAGE as u16).to_le_bytes()
            && args[18..22] == [0; 4],
        "兑换数量、滑点或费用不匹配"
    );
    let list = v["accounts"].as_array().context("兑换账户缺失")?;
    ensure!(list.len() <= 96 && data.len() < 1232, "兑换路径过长");
    let accounts = list
        .iter()
        .map(|entry| {
            let pubkey = addr(entry["pubkey"].as_str().context("兑换账户无效")?)?;
            let is_signer = entry["isSigner"].as_bool().context("缺少签名标志")?;
            let is_writable = entry["isWritable"].as_bool().context("缺少账户权限")?;
            // AMMs may also reference the authority as a non-signer in their remaining accounts.
            ensure!(!is_signer || pubkey == a.owner, "存在其他签名者");
            Ok(AccountMeta {
                pubkey,
                is_signer,
                is_writable,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    for (i, expected) in indices.into_iter().zip([
        a.owner,
        a.atas[0],
        a.atas[1],
        a.mints[0],
        a.mints[1],
        a.programs[0],
        a.programs[1],
    ]) {
        ensure!(
            accounts.get(i).is_some_and(|m| m.pubkey == expected),
            "代币合约或收款账户不匹配"
        );
    }
    ensure!(accounts[indices[0]].is_signer, "缺少钱包授权");
    let program_id = addr(JUP)?;
    if offset == 8 {
        ensure!(
            accounts.get(7).is_some_and(|m| m.pubkey == program_id),
            "禁止指定其他收款方"
        );
    }
    Ok(Instruction {
        program_id,
        accounts,
        data,
    })
}

fn build(
    q: &Quote,
    a: &Accounts,
    v: &Value,
    tables: &[AddressLookupTableAccount],
) -> Result<Vec<u8>> {
    // Rebuild all setup/cleanup and compute fees locally. Never forward arbitrary extra instructions.
    let budget = addr(BUDGET)?;
    let mut ix = vec![
        Instruction {
            program_id: budget,
            accounts: vec![],
            data: [&[2][..], &1_400_000u32.to_le_bytes()].concat(),
        },
        Instruction {
            program_id: budget,
            accounts: vec![],
            data: [&[3][..], &10_000u64.to_le_bytes()].concat(),
        },
        a.create(1)?,
    ];
    if q.intent.input == SOL {
        ix.push(a.create(0)?);
        ix.push(Instruction {
            program_id: Address::default(),
            accounts: vec![
                AccountMeta::new(a.owner, true),
                AccountMeta::new(a.atas[0], false),
            ],
            data: [&2u32.to_le_bytes()[..], &q.intent.pay.to_le_bytes()].concat(),
        });
        ix.push(Instruction {
            program_id: addr(SPL)?,
            accounts: vec![AccountMeta::new(a.atas[0], false)],
            data: vec![17],
        });
    }
    ix.push(route(q, a, &v["swapInstruction"])?);
    if q.intent.input == SOL || q.intent.output == SOL {
        ix.push(Instruction {
            program_id: addr(SPL)?,
            accounts: vec![
                AccountMeta::new(a.atas[usize::from(q.intent.output == SOL)], false),
                AccountMeta::new(a.owner, false),
                AccountMeta::new_readonly(a.owner, true),
            ],
            data: vec![9],
        });
    }
    let hash: [u8; 32] = serde_json::from_value(v["blockhashWithMetadata"]["blockhash"].clone())
        .context("缺少区块哈希")?;
    let msg = v0::Message::try_compile(&a.owner, &ix, tables, Hash::new_from_array(hash))
        .context("无法组装兑换交易")?;
    ensure!(
        msg.sanitize().is_ok()
            && msg.header.num_required_signatures == 1
            && msg.account_keys.first() == Some(&a.owner),
        "交易格式无效"
    );
    let mut bytes = vec![0; 65];
    bytes[0] = 1;
    bytes.extend(msg.serialize());
    ensure!(bytes.len() <= 1232, "交易过大，请重新报价");
    Ok(bytes)
}

fn token_units(row: &Value, owner: Address, mint: Address, program: Address) -> Result<u64> {
    if row.is_null() {
        return Ok(0);
    }
    let data = B64.decode(row["data"][0].as_str().context("代币账户缺失")?)?;
    ensure!(
        row["owner"] == program.to_string()
            && data.len() >= 165
            && data[..32] == mint.to_bytes()
            && data[32..64] == owner.to_bytes(),
        "代币账户不匹配"
    );
    Ok(u64::from_le_bytes(data[64..72].try_into().unwrap()))
}
fn simulate(q: &Quote, a: &Accounts) -> Result<u64> {
    let keys = [
        a.owner.to_string(),
        a.atas[0].to_string(),
        a.atas[1].to_string(),
    ];
    let rows = rpc(
        "getMultipleAccounts",
        json!([keys,{"encoding":"base64","commitment":"confirmed"}]),
    )?;
    let before = &rows["value"];
    let sol = before[0]["lamports"].as_u64().unwrap_or(0);
    let units =
        |rows: &Value, i: usize| token_units(&rows[i + 1], a.owner, a.mints[i], a.programs[i]);
    ensure!(
        sol >= FEE
            && if q.intent.input == SOL {
                sol - FEE >= q.intent.pay
            } else {
                units(before, 0)? >= q.intent.pay
            },
        "余额不足，请检查支付代币和 SOL 手续费"
    );
    if q.intent.input == SOL || q.intent.output == SOL {
        ensure!(
            before[1 + usize::from(q.intent.output == SOL)].is_null(),
            "已有包装 SOL 账户，请先在钱包解包"
        );
    }
    let v = rpc(
        "simulateTransaction",
        json!([B64.encode(&q.tx),{"encoding":"base64","commitment":"confirmed","sigVerify":false,"accounts":{"encoding":"base64","addresses":keys}}]),
    )?;
    ensure!(
        v["value"]["err"].is_null(),
        "链上预检失败，请核对余额、账户租金和滑点"
    );
    let after = &v["value"]["accounts"];
    let post = after[0]["lamports"].as_u64().context("缺少预检余额")?;
    let debit = sol.saturating_sub(post);
    let extra = debit.saturating_sub(if q.intent.input == SOL {
        q.intent.pay
    } else {
        0
    });
    ensure!(extra <= 5_000_000, "预计 SOL 费用过高");
    if q.intent.input != SOL {
        ensure!(
            units(before, 0)?.checked_sub(units(after, 0)?) == Some(q.intent.pay),
            "预检支付数量不符"
        );
    }
    let received = if q.intent.output == SOL {
        post.saturating_add(FEE).saturating_sub(sol)
    } else {
        units(after, 1)?.saturating_sub(units(before, 1)?)
    };
    ensure!(received >= q.minimum, "预检到账低于最低数量");
    Ok(extra.max(FEE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    fn fixture() -> (Quote, Accounts, Value, Ed25519KeyPair) {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[17; 32]).unwrap();
        let owner = bs58::encode(pair.public_key().as_ref()).into_string();
        let t = &crate::chain::samples()[2];
        let intent = Intent::new(t, false, "1", &owner).unwrap();
        let a = Accounts::new(t, &intent).unwrap();
        let mut data = vec![187, 100, 250, 204, 49, 196, 175, 20];
        data.extend(intent.pay.to_le_bytes());
        data.extend(500_000u64.to_le_bytes());
        data.extend([50, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        let accounts = [
            a.owner,
            a.atas[0],
            a.atas[1],
            a.mints[0],
            a.mints[1],
            a.programs[0],
            a.programs[1],
            addr(JUP).unwrap(),
            a.owner,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, k)| json!({"pubkey":k.to_string(),"isSigner":i==0,"isWritable":i==1||i==2}))
        .collect::<Vec<_>>();
        let v = json!({"inputMint":intent.input,"outputMint":intent.output,"inAmount":"1000000","outAmount":"500000","otherAmountThreshold":"497500","slippageBps":50,"swapMode":"ExactIn","priceImpactPct":"0.0007",
            "swapInstruction":{"programId":JUP,"data":B64.encode(data),"accounts":accounts},"blockhashWithMetadata":{"blockhash":vec![1u8;32]}});
        (parse(intent, &v).unwrap(), a, v, pair)
    }
    #[test]
    fn token2022_wallet_units_round_toward_zero_and_freeze_at_splits() {
        let mut t = crate::chain::samples()[2].clone();
        let mut v = json!({"owner":t.program,"data":{"parsed":{"type":"mint","info":{"isInitialized":true,"decimals":8,"extensions":[
            {"extension":"scaledUiAmountConfig","state":{"multiplier":"1.25","newMultiplier":"2.5","newMultiplierEffectiveTimestamp":10000}}
        ]}}}});
        assert!(read_scale(&t, &v, 9900).is_err());
        assert!(read_scale(&t, &v, 10100).is_err());
        t.scale = Some(read_scale(&t, &v, 7000).unwrap());
        assert_eq!(display(&t, 100_000_000, false), "1.25");
        assert_eq!(display(&t, 100_000_000, true), "100");
        assert_eq!(Intent::new(&t, true, "1.25", "").unwrap().pay, 100_000_000);
        assert_eq!(
            Intent::new(&t, true, "1.25000001", "").unwrap().pay,
            100_000_000
        );
        t.scale = Some(read_scale(&t, &v, 12000).unwrap());
        assert_eq!(display(&t, 100_000_000, false), "2.5");
        assert_eq!(Intent::new(&t, true, "2.5", "").unwrap().pay, 100_000_000);
        v["data"]["parsed"]["info"]["decimals"] = json!(6);
        assert!(read_scale(&t, &v, 12000).is_err());
    }
    #[test]
    fn exact_quantities_and_price_guards() {
        assert!(rpc("sendTransaction", json!([])).is_err());
        for s in [
            "0",
            "-0.2",
            "1e5",
            "0.0000001",
            "99999999999999999999999",
            "1,01",
            "1.2.2",
        ] {
            assert!(units(s, 6).is_err(), "{s}");
        }
        assert_eq!(units("1.000001", 6).unwrap(), 1000001);
        assert_eq!(units("0.1000000000", 6).unwrap(), 100000);
        let (q, _, v, _) = fixture();
        for (field, new) in [
            ("inputMint", json!(SOL)),
            ("outputMint", json!(USDC)),
            ("swapMode", json!("ExactOut")),
            ("inAmount", json!("1000001")),
            ("slippageBps", json!(51)),
            ("otherAmountThreshold", json!("496000")),
            ("priceImpactPct", json!("-0.41")),
        ] {
            let mut bad = v.clone();
            bad[field] = new;
            assert!(parse(q.intent.clone(), &bad).is_err(), "{field}");
        }
    }
    #[test]
    fn reject_extra_authority_and_different_destination() {
        let (q, a, v, _) = fixture();
        build(&q, &a, &v, &[]).unwrap();
        for idx in 0..8 {
            let mut bad = v.clone();
            bad["swapInstruction"]["accounts"][idx]["pubkey"] = json!(SOL);
            assert!(build(&q, &a, &bad, &[]).is_err(), "{idx}");
        }
        let mut bad = v.clone();
        bad["swapInstruction"]["accounts"][1]["isSigner"] = json!(true);
        assert!(build(&q, &a, &bad, &[]).is_err());
        let mut changed = v.clone();
        changed["swapInstruction"]["programId"] = json!(SPL);
        assert!(build(&q, &a, &changed, &[]).is_err());
        for idx in [0, 8, 16, 24, 26] {
            let mut bad = v.clone();
            let mut data = B64
                .decode(v["swapInstruction"]["data"].as_str().unwrap())
                .unwrap();
            data[idx] ^= 1;
            bad["swapInstruction"]["data"] = json!(B64.encode(data));
            assert!(build(&q, &a, &bad, &[]).is_err());
        }
    }
    #[test]
    fn wallet_must_sign_exact_message_before_expiry() {
        let (mut q, a, v, pair) = fixture();
        q.tx = build(&q, &a, &v, &[]).unwrap();
        let mut signed = q.tx.clone();
        assert!(q.verify(signed.clone()).is_err());
        let signature = pair.sign(&signed[65..]);
        signed[1..65].copy_from_slice(signature.as_ref());
        assert_eq!(
            q.verify(signed.clone()).unwrap().signature,
            bs58::encode(signature.as_ref()).into_string()
        );
        for idx in [0, 20, 66] {
            let mut bad = signed.clone();
            bad[idx] ^= 1;
            assert!(q.verify(bad).is_err());
        }
        q.at -= std::time::Duration::from_secs(46);
        assert!(q.verify(signed).is_err());
    }

    #[test]
    #[ignore = "unsigned build and read-only Solana RPC. Never signs or broadcasts"]
    fn live_unsigned_build() -> Result<()> {
        let (test, _, _, _) = fixture();
        let owner = &test.intent.owner;
        for (idx, t) in crate::chain::samples()[..3].iter().enumerate() {
            if idx == 1 {
                continue;
            }
            let mut t = t.clone();
            if t.mint == SOL {
                t.program = SPL.to_owned()
            }
            for sell in [false, true] {
                let intent = Intent::new(&t, sell, if sell { "0.1" } else { "10" }, owner)?;
                std::thread::sleep(std::time::Duration::from_millis(2200));
                let v = crate::chain::read_json(
                    agent()
                        .get("https://api.jup.ag/swap/v2/build")
                        .query("inputMint", &intent.input)
                        .query("outputMint", &intent.output)
                        .query("amount", &intent.pay.to_string())
                        .query("slippageBps", "50")
                        .query("taker", owner)
                        .query("maxAccounts", "32"),
                    None,
                )?;
                let mut q = parse(intent, &v)?;
                let a = Accounts::new(&t, &q.intent)?;
                let tables = lookups(&v)?;
                q.tx = build(&q, &a, &v, &tables)?;
                println!(
                    "{} sell={} {} bytes, {} on-chain tables",
                    t.symbol,
                    sell,
                    q.tx.len(),
                    tables.len()
                );
                ensure!(q.tx[1..65] == [0; 64]);
                ensure!(
                    simulate(&q, &a).is_err(),
                    "unfunded test account must not be accepted"
                );
            }
        }
        Ok(())
    }
}
