//! Each action is scoped to a single account and one selected currency.
//! No deposit addresses, withdrawals, borrowing, sub-accounts, or automatic retries.
use super::*;
use crate::market::s;
use serde_json::{json, Value as V};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    IntoTrading,
    IntoFunding,
    Convert,
    Repay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Lot {
    pub id: u64,
    pub market: String,
    pub price: D,
    pub fee: D,
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub(super) struct Coin {
    pub name: String,
    pub amount: Option<D>,
    pub lot: Option<Lot>,
}
impl Coin {
    fn new(name: &str, amount: Option<D>) -> Self {
        Self {
            name: name.into(),
            amount,
            lot: None,
        }
    }
    pub fn label(&self) -> String {
        let suffix = self
            .lot
            .as_ref()
            .map(|l| format!(" · #{}", l.id))
            .unwrap_or_default();
        format!(
            "{}{}{}",
            self.name,
            self.amount
                .map(|n| format!("   {}", n.normalize()))
                .unwrap_or_default(),
            suffix
        )
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    pub from: Vec<Coin>,
    pub to: Vec<Coin>,
}

#[derive(Clone, Debug)]
pub(in crate::desk) struct Plan {
    pub(super) way: Way,
    pub(super) from: Coin,
    pub(super) to: Option<Coin>,
    pub(super) amount: D,
}

impl Way {
    pub fn transfer(self) -> bool {
        matches!(self, Self::IntoFunding | Self::IntoTrading)
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::IntoTrading => "资金账户 → 交易账户",
            Self::IntoFunding => "交易账户 → 资金账户",
            Self::Convert => "小额兑换",
            Self::Repay => "一键还债",
        }
    }
    fn accounts(self) -> Result<(&'static str, &'static str)> {
        match self {
            Self::IntoTrading => Ok(("6", "18")),
            Self::IntoFunding => Ok(("18", "6")),
            _ => bail!("无效的划转方向"),
        }
    }
    fn path(self) -> &'static str {
        match self {
            Self::IntoTrading => "/api/v5/asset/balances",
            Self::IntoFunding => "/api/v5/account/max-withdrawal",
            Self::Convert => "/api/v5/trade/easy-convert-currency-list?source=1",
            Self::Repay => "/api/v5/trade/one-click-repay-currency-list-v2",
        }
    }
    pub fn read(self, session: &Session) -> Result<Catalog> {
        if session.mode == 1 {
            ensure!(self == Self::Convert, "请选择 OKX 账户");
            return server_holdings(&session.call("/spot/holdings", None)?);
        }
        ensure!(matches!(session.mode, 2 | 3), "请选择 OKX 账户");
        parse(self, &session.call(self.path(), None)?)
    }
}

fn server_holdings(data: &V) -> Result<Catalog> {
    ensure!(
        data["mode"] == "simulation" && data["source"] == "simulation",
        "账户类型发生变化，请重新连接"
    );
    let mut result = Catalog {
        from: Vec::new(),
        to: vec![Coin::new("USDT", None)],
    };
    for item in data["list"].as_array().context("资金列表格式错误")? {
        let symbol = s(&item["symbol"]);
        let Some(base) = symbol
            .strip_suffix("-USDT")
            .filter(|base| base.starts_with('X'))
        else {
            continue;
        };
        currency(base)?;
        let qty = number(&s(&item["qty"]))?;
        let price = number(&s(&item["markPrice"]))?;
        if qty
            .checked_mul(price)
            .is_some_and(|value| value > D::ZERO && value <= D::from(10))
        {
            result.from.push(Coin::new(base, Some(qty)));
        }
    }
    Ok(result)
}

fn currency(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 32
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'),
        "币种信息异常"
    );
    Ok(())
}

fn parse(way: Way, response: &V) -> Result<Catalog> {
    let rows = response.as_array().context("资金列表格式错误")?;
    let mut result = Catalog::default();
    if rows.is_empty() {
        return Ok(result);
    }
    let list = |values: &V, label: &str, qty: &str| -> Result<Vec<Coin>> {
        let mut options = vec![];
        let mut seen = HashSet::new();
        for item in values.as_array().context("资金列表格式错误")? {
            let name = if label.is_empty() {
                s(item)
            } else {
                s(&item[label])
            };
            currency(&name)?;
            ensure!(seen.insert(name.clone()), "币种信息重复，请刷新");
            let amount = if qty.is_empty() {
                None
            } else {
                let v = s(&item[qty]);
                if v.is_empty() {
                    continue;
                }
                let d = D::from_str_exact(&v).context("余额精度无效")?;
                if d <= D::ZERO {
                    continue;
                }
                Some(d)
            };
            options.push(Coin::new(&name, amount));
        }
        Ok(options)
    };
    match way {
        Way::IntoTrading => result.from = list(response, "ccy", "availBal")?,
        Way::IntoFunding => result.from = list(response, "ccy", "maxWd")?,
        Way::Convert => {
            result.from = list(&rows[0]["fromData"], "fromCcy", "fromAmt")?;
            result.to = list(&rows[0]["toCcy"], "", "")?;
        }
        Way::Repay => {
            result.from = list(&rows[0]["debtData"], "debtCcy", "debtAmt")?;
            result.to = list(&rows[0]["repayData"], "repayCcy", "repayAmt")?;
        }
    }
    Ok(result)
}

impl Catalog {
    pub fn paper(d: &Desk, way: Way) -> Self {
        let mut list = Self::default();
        if way.transfer() {
            let max = if way == Way::IntoTrading {
                d.book.funding
            } else {
                d.book.free()
            };
            if max > D::ZERO {
                list.from.push(Coin::new("USDT", Some(max)));
            }
        } else if way == Way::Convert {
            for p in &d.book.positions {
                let o = &p.order;
                if o.kind != Kind::Spot || !o.long || o.market.starts_with("5:") {
                    continue;
                }
                let Ok(t) = d.current(&o.market) else {
                    continue;
                };
                let Some(value) = t.price.checked_mul(o.qty) else {
                    continue;
                };
                if value <= D::ZERO || value > D::from(10) {
                    continue;
                }
                list.from.push(Coin {
                    name: t.label.clone(),
                    amount: Some(o.qty),
                    lot: Some(Lot {
                        id: o.id,
                        market: o.market.clone(),
                        price: t.price,
                        fee: o.fee(t.price, false),
                    }),
                });
            }
            list.to.push(Coin::new("USDT", None));
        }
        list
    }

    pub fn check(&self, plan: &Plan) -> Result<()> {
        let current = self
            .from
            .iter()
            .find(|c| c.name == plan.from.name && c.lot == plan.from.lot)
            .context("余额或报价已变化，请刷新")?;
        ensure!(plan.amount > D::ZERO, "金额无效");
        if plan.way.transfer() {
            ensure!(
                plan.to.is_none() && plan.amount <= current.amount.context("无可划转余额")?,
                "可划转余额不足"
            );
        } else {
            ensure!(
                current.amount == Some(plan.amount) && current == &plan.from,
                "余额或报价已变化，请刷新"
            );
            let to = plan.to.as_ref().context("请选择目标币种")?;
            ensure!(self.to.contains(to), "目标币种或余额已变化，请刷新");
            ensure!(
                plan.way != Way::Convert || current.name != to.name,
                "请选择不同币种"
            );
        }
        Ok(())
    }
}

impl Plan {
    pub fn details(&self) -> String {
        let n = self.amount.normalize();
        let coin = &self.from.name;
        let target = self
            .to
            .as_ref()
            .map(|v| v.name.as_str())
            .unwrap_or_default();
        if let Some(lot) = &self.from.lot {
            return format!(
                "{} · #{}\n{} {}\n{} {} USDT\n{} {} USDT\n{} {} USDT",
                coin,
                lot.id,
                "卖出",
                n,
                "最新价",
                lot.price,
                "预估手续费",
                lot.fee,
                "预计到账",
                (self.amount * lot.price - lot.fee).normalize()
            );
        }
        match self.way {
            Way::Convert => {
                format!("{n} {coin} → {target}\n交易账户 · 整笔兑换，到账按实际成交计算。")
            }
            Way::Repay => {
                let available = self
                    .to
                    .as_ref()
                    .and_then(|v| v.amount)
                    .unwrap_or_default()
                    .normalize();
                format!("待还本息  {n} {coin}\n还款币种  {target}\n可用  {available} {target}\n仅使用选定币种，可能发生兑换或部分偿还。")
            }
            _ => format!("{}\n{n} {coin}", self.way.title()),
        }
    }

    pub fn paper(&self, d: &mut Desk) -> Result<()> {
        d.personal.can_write()?;
        Catalog::paper(d, self.way).check(self)?;
        let mut b = d.book.clone();
        if self.way.transfer() {
            b.transfer(self.amount, self.way == Way::IntoTrading)?;
        } else {
            let lot = self.from.lot.as_ref().context("请选择现货")?;
            ensure!(self.way == Way::Convert, "仅支持现货兑换");
            b.close(lot.id, None, lot.price, "小额兑换")?;
        }
        d.persist(b)
    }

    fn request(&self, id: &str) -> Result<(&'static str, V)> {
        ensure!(
            self.from.lot.is_none() && self.amount > D::ZERO,
            "资金请求无效"
        );
        let coin = &self.from.name;
        currency(coin)?;
        if self.way.transfer() {
            let (from, to) = self.way.accounts()?;
            return Ok((
                "/api/v5/asset/transfer",
                json!({"type":"0","from":from,"to":to,"ccy":coin,"amt":self.amount.normalize().to_string(),"clientId":id,"loanTrans":false,"omitPosRisk":"false"}),
            ));
        }
        let target = &self.to.as_ref().context("请选择目标币种")?.name;
        currency(target)?;
        Ok(match self.way {
            Way::Convert => (
                "/api/v5/trade/easy-convert",
                json!({"fromCcy":[coin],"toCcy":target,"source":"1"}),
            ),
            Way::Repay => (
                "/api/v5/trade/one-click-repay-v2",
                json!({"debtCcy":coin,"repayCcyList":[target]}),
            ),
            _ => bail!("资金请求无效"),
        })
    }

    // No automatic retry of a POST. A 200 response is not proof of settlement.
    fn receipt(&self, data: &V, id: &str) -> Result<(String, bool)> {
        let rows = data
            .as_array()
            .filter(|v| v.len() == 1)
            .context("回报待核对")?;
        let row = &rows[0];
        let source = &self.from.name;
        let target = self
            .to
            .as_ref()
            .map(|v| v.name.as_str())
            .unwrap_or_default();
        match self.way {
            Way::IntoFunding | Way::IntoTrading => {
                let (from, to) = self.way.accounts()?;
                ensure!(
                    row["ccy"] == source.as_str()
                        && row["clientId"] == id
                        && !s(&row["transId"]).is_empty()
                        && row["from"] == from
                        && row["to"] == to
                        && s(&row["amt"]).parse::<D>().ok() == Some(self.amount),
                    "划转回报待核对"
                );
                Ok((
                    format!("划转已受理 · {} · {}", source, s(&row["transId"])),
                    false,
                ))
            }
            Way::Convert => {
                ensure!(
                    row["fromCcy"] == source.as_str() && row["toCcy"] == target,
                    "兑换回报待核对"
                );
                match s(&row["status"]).as_str() {
                    "filled" => {
                        let received = s(&row["fillToSz"]).parse::<D>()?;
                        ensure!(
                            received > D::ZERO
                                && s(&row["fillFromSz"]).parse::<D>().ok() == Some(self.amount),
                            "兑换回报待核对"
                        );
                        Ok((format!("兑换成交 · {received} {target}"), false))
                    }
                    "running" => Ok((format!("兑换处理中 · {source} → {target}"), true)),
                    "failed" => Ok(("兑换失败，请核对余额".into(), false)),
                    _ => bail!("兑换回报待核对"),
                }
            }
            Way::Repay => {
                ensure!(
                    row["debtCcy"] == source.as_str()
                        && row["repayCcyList"] == json!([target])
                        && !s(&row["ts"]).is_empty(),
                    "还款回报待核对"
                );
                Ok((format!("还款已受理 · {source} · 请核对剩余负债"), true))
            }
        }
    }

    pub fn send(
        &self,
        session: &Session,
        id: &str,
        deadline: Instant,
        submitted: &mut bool,
    ) -> Result<(String, bool)> {
        ensure!(
            session.can_trade() && matches!(session.mode, 1..=3) && !session.expired(),
            "账户为只读，无法操作"
        );
        self.way.read(session)?.check(self)?;
        ensure!(
            Instant::now() < deadline && !session.expired(),
            "确认超时，请重新核对"
        );
        if session.mode == 1 {
            ensure!(
                self.way == Way::Convert && self.to.as_ref().is_some_and(|t| t.name == "USDT"),
                "请选择现货"
            );
            let order = Order {
                market: format!("1:{}-USDT", self.from.name),
                long: true,
                qty: self.amount,
                kind: Kind::Spot,
                leverage: 1,
                ..Default::default()
            };
            return session
                .send_order(
                    &Operation::Spot { order, sell: true },
                    id,
                    submitted,
                    None,
                    None,
                )
                .map(|msg| (msg, false));
        }
        let (route, body) = self.request(id)?;
        *submitted = true;
        let data = session.call(route, Some(body))?;
        self.receipt(&data, id)
    }
}
