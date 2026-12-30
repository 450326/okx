//! Private requests are session-only. Never send exchange secrets to a configurable URL.
mod fills;
use crate::{
    book::{fmt, Kind, Order},
    market::{client, dec, encoded, response, s, OKX},
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
pub(crate) use fills::Fill;
use hmac::{Hmac, Mac};
use rust_decimal::Decimal as D;
use serde_json::{json, Value as V};
use sha2::Sha256;
use zeroize::ZeroizeOnDrop;

pub(crate) struct Protection {
    pub remote: Option<crate::remote::link::Peer>,
    pub cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub tp: D,
    pub sl: D,
    pub expires: std::time::Instant,
    pub until: i64,
    pub reference: D,
}
impl Protection {
    fn check(&self, o: &Order) -> Result<()> {
        ensure!(
            !self.cancelled.load(std::sync::atomic::Ordering::Acquire)
                && self.remote.as_ref().is_none_or(|p| p.live()),
            "自动交易已暂停"
        );
        ensure!(
            std::time::Instant::now() < self.expires && crate::book::now() < self.until,
            "自动交易授权已超时"
        );
        ensure!(
            o.kind == Kind::Swap
                && o.market.starts_with("0:")
                && o.market.ends_with("-USDT-SWAP")
                && o.limit.is_none()
                && !o.high_leverage
                && (1..=50).contains(&o.leverage)
                && !o.cross
                && o.tp.is_some()
                && o.sl.is_some()
                && self.tp > D::ZERO
                && self.tp < D::from(100)
                && self.sl > D::ZERO
                && self.sl * D::from(o.leverage) < D::from(100),
            "自动交易必须使用逐仓市价和双向保护"
        );
        Ok(())
    }
    // Round toward entry. If the venue tick collapses either stop, reject the entire order.
    fn attached(&self, o: &Order, last: D, tick: D) -> Result<V> {
        self.check(o)?;
        ensure!(last > D::ZERO && tick > D::ZERO, "交易所价格或精度无效");
        ensure!(
            (last - self.reference).abs() <= self.reference * D::new(5, 3),
            "交易所价格变化过大，停止委托"
        );
        let tp = o.tp.context("缺少止盈")?;
        let sl = o.sl.context("缺少止损")?;
        let round = |v: D, up: bool| -> Result<D> {
            let n = v.checked_div(tick).context("保护价格异常")?;
            (if up { n.ceil() } else { n.floor() })
                .checked_mul(tick)
                .context("保护价格异常")
        };
        let tp = round(tp, !o.long)?;
        let sl = round(sl, o.long)?;
        let protected = Order {
            tp: Some(tp),
            sl: Some(sl),
            ..o.clone()
        };
        protected.validate(last)?;
        Ok(
            json!([{"tpTriggerPx":tp.normalize().to_string(),"tpOrdPx":"-1","tpTriggerPxType":"last",
                   "slTriggerPx":sl.normalize().to_string(),"slOrdPx":"-1","slTriggerPxType":"last"}]),
        )
    }
}

#[derive(Clone, ZeroizeOnDrop)]
pub struct Session {
    pub mode: i32,
    endpoint: String,
    key: String,
    secret: String,
    pass: String,
    writable: bool,
    account_id: String,
    #[zeroize(skip)]
    tokens: Option<std::sync::Arc<crate::center::Tokens>>,
}
#[derive(Clone, Default)]
pub struct Item {
    pub id: String,
    // A market key includes its venue and product. Display names are not unique.
    pub(crate) market: String,
    pub(crate) order_type: String,
    pub(crate) attached_stops: bool,
    pub(crate) position: Option<PositionData>,
    pub title: String,
    pub caption: String,
    pub detail: String,
    pub value: String,
    pub gain: bool,
}
#[derive(Clone, Default)]
pub(crate) struct PositionData {
    pub spot: bool,
    pub quantity: D,
    pub entry: Option<D>,
    pub liquidation: Option<D>,
    pub mark: Option<D>,
    pub margin: Option<D>,
    pub pnl: Option<D>,
    pub ratio: Option<D>,
}

impl PositionData {
    fn from_snapshot(r: &V, server: bool, quantity: D) -> Self {
        let read = |k: &str| s(&r[k]).parse::<D>().ok();
        Self {
            quantity,
            entry: read(if server { "entryPrice" } else { "avgPx" }),
            liquidation: read(if server { "liquidationPrice" } else { "liqPx" })
                .filter(|p| *p > D::ZERO),
            mark: read(if server { "markPrice" } else { "markPx" }),
            margin: read("margin"),
            pnl: read(if server { "unrealizedPnl" } else { "upl" }),
            ratio: read(if server { "roe" } else { "uplRatio" }),
            ..Default::default()
        }
    }
}

fn has_stops(r: &V) -> bool {
    let triggered = |v: &V| {
        [
            "takeProfitPrice",
            "stopLossPrice",
            "tpTriggerPx",
            "slTriggerPx",
        ]
        .iter()
        .any(|k| dec(&v[*k]) > D::ZERO)
    };
    triggered(r)
        || r["attachAlgoOrds"]
            .as_array()
            .is_some_and(|list| list.iter().any(triggered))
}
// Read-only fields from the balance snapshot. Never use equity or credit to size orders.
#[derive(Default)]
pub(crate) struct CurrencyBalance {
    pub equity: Option<D>,
    pub cash: Option<D>,
    pub available: Option<D>,
    pub frozen: Option<D>,
    pub usd: Option<D>,
    pub cost: Option<D>,
    pub mark: Option<D>,
    pub pnl: Option<D>,
    pub pnl_ratio: Option<D>,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Exposure {
    pub id: String,
    pub market: String,
    pub qty: D,
    pub long: bool,
}
#[derive(Default)]
pub struct Account {
    pub(crate) fills: Vec<Fill>,
    pub(crate) cash: std::collections::HashMap<String, D>,
    pub(crate) coins: std::collections::BTreeMap<String, CurrencyBalance>,
    pub(crate) spot_orders_loaded: bool,
    pub(crate) orders_partial: bool,
    pub(crate) spot_loaded: bool,
    pub(crate) history_time: std::collections::HashMap<String, i64>,
    pub(crate) exposure: Vec<Exposure>,
    pub(crate) isolated: std::collections::HashSet<String>,
    pub(crate) incomplete: bool,
    pub equity: D,
    pub available: D,
    pub pnl: D,
    pub positions: Vec<Item>,
    pub(crate) stops: std::collections::HashMap<String, (Option<D>, Option<D>)>,
    pub orders: Vec<Item>,
    pub history: Vec<Item>,
    pub(crate) receipts: std::collections::HashMap<String, String>,
}
#[derive(Clone)]
pub enum Operation {
    Open(Order),
    /// Manual, fully funded cash trades only. Never interpret a sale as a short.
    Spot {
        order: Order,
        sell: bool,
    },
    Close(String, Option<D>),
    Cancel(String),
    Margin(String, D),
    Stops(String, Option<D>, Option<D>),
    Sync,
}
impl Operation {
    pub(crate) fn check_market(&self) -> Result<()> {
        let key = match self {
            Self::Open(order) | Self::Spot { order, .. } => &order.market,
            Self::Close(id, _) | Self::Cancel(id) | Self::Margin(id, _) | Self::Stops(id, ..) => id,
            Self::Sync => return Ok(()),
        };
        ensure!(!key.starts_with("D:"), "期货期权仅支持专用模拟账本");
        ensure!(!key.starts_with("5:"), crate::market::READ_ONLY);
        Ok(())
    }
}
mod spot;
fn order_receipt(r: &V, server: bool, instrument: &str, id: &str, summary: &str) -> String {
    use std::fmt::Write;
    let mut out = format!(
        "{instrument}   ·   {}\n{summary}\n\n订单号    {id}\n",
        if server { "服务器模拟" } else { "OKX" }
    );
    for (label, server_key, okx_key) in [
        ("状态", "status", "state"),
        ("类型", "orderType", "ordType"),
        ("方向", "action", "posSide"),
        ("模式", "marginMode", "tdMode"),
        ("杠杆", "leverage", "lever"),
        ("委托价", "price", "px"),
        ("成交均价", "avgFillPrice", "avgPx"),
        ("成交数量", "filledQty", "accFillSz"),
        ("成交金额", "notional", ""),
        ("手续费", "fee", "fee"),
        ("费用币种", "", "feeCcy"),
        ("已实现盈亏", "realizedPnl", "pnl"),
        ("止盈价", "takeProfitPrice", "tpTriggerPx"),
        ("止损价", "stopLossPrice", "slTriggerPx"),
        ("客户订单号", "", "clOrdId"),
        ("原因", "rejectReason", "cancelSourceReason"),
        ("提交时间", "createdAt", "cTime"),
        ("成交时间", "filledAt", "fillTime"),
        ("更新时间", "updatedAt", "uTime"),
    ] {
        let field = if server { server_key } else { okx_key };
        if field.is_empty() {
            continue;
        }
        let mut value = s(&r[field]);
        if value.is_empty() {
            continue;
        }
        if label.ends_with("时间") {
            let time = if server {
                chrono::DateTime::parse_from_rfc3339(&value)
                    .ok()
                    .map(|t| t.with_timezone(&chrono::Local))
            } else {
                value
                    .parse::<i64>()
                    .ok()
                    .filter(|t| *t > 0)
                    .and_then(chrono::DateTime::from_timestamp_millis)
                    .map(|t| t.with_timezone(&chrono::Local))
            };
            if let Some(time) = time {
                value = time.format("%Y-%m-%d %H:%M:%S").to_string();
            }
        }
        let _ = writeln!(out, "{label}    {value}");
    }
    out
}
pub fn base(value: &str) -> Result<String> {
    let url = url::Url::parse(value.trim())?;
    ensure!(
        url.scheme() == "https"
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "服务地址必须为有效的 HTTPS 地址"
    );
    let root = url.as_str().trim_end_matches('/');
    Ok(if root.ends_with("/api/v1") {
        root.into()
    } else {
        format!("{root}/api/v1")
    })
}
fn sign(secret: &str, prehash: &str) -> Result<String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|_| anyhow::anyhow!("HMAC 密钥无效"))?;
    mac.update(prehash.as_bytes());
    Ok(STANDARD.encode(mac.finalize().into_bytes()))
}
impl Session {
    pub fn login(
        mode: i32,
        endpoint: String,
        key: String,
        secret: String,
        pass: String,
    ) -> Result<Self> {
        ensure!(
            (1..=3).contains(&mode) && !key.is_empty() && !secret.is_empty(),
            "请完整填写登录信息"
        );
        if mode == 1 {
            let endpoint = base(&endpoint)?;
            let mut data =
                crate::center::post(&endpoint, "login", json!({"email":key,"password":secret}))?;
            if data["twoFactorRequired"] == true {
                ensure!(!pass.is_empty(), "请填写动态验证码");
                data = crate::center::post(
                    &endpoint,
                    "2fa/verify",
                    json!({"challengeToken":data["challengeToken"],"code":pass}),
                )?;
            }
            return Self::server(endpoint, &data);
        }
        ensure!(!pass.is_empty(), "请填写 Passphrase");
        let mut session = Self {
            mode,
            endpoint: OKX.into(),
            key,
            secret,
            pass,
            writable: false,
            account_id: String::new(),
            tokens: None,
        };
        let config = session.call("/api/v5/account/config", None)?;
        session.account_id = s(&config[0]["uid"]);
        let perms = s(&config[0]["perm"]);
        ensure!(
            !perms.split(',').any(|p| p.trim() == "withdraw"),
            "请使用不含提现权限的密钥"
        );
        ensure!(
            perms.split(',').any(|p| p.trim() == "read_only"),
            "需要读取权限"
        );
        session.writable =
            perms.split(',').any(|p| p.trim() == "trade") && config[0]["posMode"] == "net_mode";
        Ok(session)
    }
    fn server(endpoint: String, data: &V) -> Result<Self> {
        Ok(Self {
            mode: 1,
            endpoint,
            key: String::new(),
            secret: String::new(),
            pass: String::new(),
            writable: true,
            account_id: s(&data["user"]["id"]),
            tokens: Some(std::sync::Arc::new(crate::center::Tokens::new(data)?)),
        })
    }
    pub(crate) fn guest(host: &str) -> Result<Self> {
        let endpoint = base(host)?;
        let data = crate::center::post(&endpoint, "guest", json!({}))?;
        ensure!(data["user"]["isGuest"] == true, "服务未返回游客账户");
        Self::server(endpoint, &data)
    }
    pub(crate) fn expired(&self) -> bool {
        self.tokens.as_ref().is_some_and(|t| t.expired())
    }
    pub(crate) fn logout(&self) -> Result<()> {
        ensure!(self.mode == 1, "未知操作");
        ensure!(
            self.call("/auth/logout", Some(json!({})))?["loggedOut"] == true,
            "服务未返回成功状态"
        );
        Ok(())
    }
    pub(crate) fn ai_identity(&self) -> Result<String> {
        ensure!(
            !self.account_id.is_empty(),
            "无法核实账户身份，禁止自动交易"
        );
        use sha2::Digest;
        Ok(format!(
            "{:x}",
            Sha256::digest(format!(
                "{}|{}|{}",
                self.mode, self.endpoint, self.account_id
            ))
        ))
    }
    pub fn can_trade(&self) -> bool {
        self.writable
    }
    pub fn label(&self) -> String {
        let name = match self.mode {
            1 => "服务器模拟",
            2 => "OKX 模拟盘",
            _ => "OKX 实盘",
        };
        format!("{name}{}", if self.writable { "" } else { " · 只读" })
    }
    pub(crate) fn call(&self, path: &str, body: Option<V>) -> Result<V> {
        if self.mode == 1 {
            return self
                .tokens
                .as_ref()
                .context("请重新登录")?
                .request(&self.endpoint, path, body);
        }
        let method = if body.is_some() { "POST" } else { "GET" };
        let text = body.map(|v| v.to_string());
        let mut req = client().request(method, &format!("{}{path}", self.endpoint));
        ensure!(self.mode == 2 || self.mode == 3, "请重新登录");
        {
            let stamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let sig = sign(
                &self.secret,
                &format!("{stamp}{method}{path}{}", text.as_deref().unwrap_or("")),
            )?;
            req = req
                .set("OK-ACCESS-KEY", &self.key)
                .set("OK-ACCESS-SIGN", &sig)
                .set("OK-ACCESS-PASSPHRASE", &self.pass)
                .set("OK-ACCESS-TIMESTAMP", &stamp);
            if self.mode == 2 {
                req = req.set("x-simulated-trading", "1");
            }
        }
        let v = response(req, text.as_deref())?;
        ensure!(!v["data"].is_null(), "服务未返回数据");
        Ok(v["data"].clone())
    }
    pub fn equity_history(&self, range: &str) -> Result<Vec<(i64, D)>> {
        ensure!(
            self.mode == 1 && matches!(range, "1d" | "7d" | "30d" | "90d" | "1y"),
            "仅支持模拟账户"
        );
        let data = self.call(
            &format!("/account/equity-history?mode=simulation&range={range}"),
            None,
        )?;
        ensure!(
            data["source"] == "simulation"
                && data["mode"] == "simulation"
                && data["range"] == range,
            "账户类型发生变化，请重新连接"
        );
        let rows = data["points"].as_array().context("权益历史无效")?;
        let mut points = Vec::with_capacity(rows.len());
        for r in rows {
            let ts = r["ts"]
                .as_i64()
                .filter(|v| (0..253402300800000).contains(v))
                .context("权益历史无效")?
                / 1000;
            let amount = s(&r["equity"]).parse::<D>().context("权益历史无效")?;
            points.push((ts, amount));
        }
        points.sort_by_key(|p| p.0);
        Ok(points)
    }
    pub fn account(&self) -> Result<Account> {
        let server = self.mode == 1;
        let mut a = Account::default();
        let assets = self.call(
            if server {
                "/account/assets"
            } else {
                "/api/v5/account/balance"
            },
            None,
        )?;
        if server {
            ensure!(
                assets["source"] == "simulation",
                "服务器没有返回模拟账户，已拒绝"
            );
            a.equity = dec(&assets["equity"]);
            a.available = dec(&assets["availableBalance"]);
            a.pnl = dec(&assets["unrealizedPnl"]);
            let read = |key: &str| s(&assets[key]).parse::<D>().ok();
            a.coins.insert(
                "USDT".into(),
                CurrencyBalance {
                    equity: read("equity"),
                    cash: read("walletBalance"),
                    available: read("availableBalance"),
                    frozen: read("positionMargin")
                        .zip(read("orderMargin"))
                        .and_then(|(p, o)| p.checked_add(o)),
                    ..Default::default()
                },
            );
        } else {
            let rows = assets[0]["details"].as_array().context("余额数据缺失")?;
            a.load_cash(rows);
            let coin = rows.iter().find(|r| r["ccy"] == "USDT").unwrap_or(&V::Null);
            a.equity = dec(&coin["eq"]);
            a.available = dec(&coin["availEq"]);
            a.pnl = dec(&coin["upl"]);
        }
        for (kind, route) in if server {
            ["/positions", "/orders/open", "/orders/history"]
        } else {
            [
                "/api/v5/account/positions?instType=SWAP",
                "/api/v5/trade/orders-pending?instType=SWAP",
                "/api/v5/trade/orders-history?instType=SWAP&limit=40",
            ]
        }
        .iter()
        .enumerate()
        {
            let result = self.call(route, None)?;
            if server {
                ensure!(
                    result["source"] == "simulation" && result["mode"] == "simulation",
                    "账户类型发生变化，请重新连接"
                );
            }
            let rows = if server { &result["list"] } else { &result };
            let rows = rows.as_array().context("无法读取列表")?;
            if kind == 0 {
                a.incomplete = rows.len() >= 100
                    || result["total"]
                        .as_u64()
                        .is_some_and(|n| n > rows.len() as u64);
            } else if kind == 1 {
                a.orders_partial = rows.len() >= 100
                    || result["total"]
                        .as_u64()
                        .is_some_and(|n| n > rows.len() as u64);
            }
            for r in rows.iter().take(100) {
                let instrument = s(&r[if server { "symbol" } else { "instId" }]);
                if !server && !instrument.ends_with("-USDT-SWAP") {
                    if kind == 0 && !dec(&r["pos"]).is_zero() {
                        a.incomplete = true;
                    }
                    continue;
                }
                let qty = dec(&r[if server {
                    "qty"
                } else if kind == 0 {
                    "pos"
                } else {
                    "sz"
                }]);
                if qty.is_zero() {
                    continue;
                }
                let side = if kind == 0 && !server {
                    if r["posSide"] == "short" {
                        "short".into()
                    } else if qty > D::ZERO {
                        "long".into()
                    } else {
                        "short".into()
                    }
                } else {
                    s(&r["side"])
                };
                let raw = if server && kind != 0 && !s(&r["orderId"]).is_empty() {
                    s(&r["orderId"])
                } else {
                    s(&r[if server {
                        "id"
                    } else if kind == 0 {
                        "posId"
                    } else {
                        "ordId"
                    }])
                };
                let pnl = dec(&r[if server { "unrealizedPnl" } else { "upl" }]);
                let category = s(&r[if server { "status" } else { "state" }]);
                let mut item = Item {
                    id: raw,
                    market: format!("0:{instrument}"),
                    order_type: s(&r[if server { "orderType" } else { "ordType" }]),
                    attached_stops: has_stops(r),
                    position: None,
                    title: instrument.clone(),
                    caption: format!(
                        "{} · {} {}",
                        side,
                        qty.abs(),
                        if server { "币" } else { "张" }
                    ),
                    detail: category,
                    value: s(&r[if server { "price" } else { "px" }]),
                    gain: pnl >= D::ZERO,
                };
                if kind == 0 {
                    item.position = Some(PositionData::from_snapshot(r, server, qty.abs()));
                    item.detail = format!(
                        "均价 {}",
                        s(&r[if server { "entryPrice" } else { "avgPx" }])
                    );
                    item.value = fmt(pnl, 4);
                    if !server {
                        item.id =
                            format!("{instrument}|{}|{qty}|{}", s(&r["mgnMode"]), s(&r["posId"]));
                    }
                    if server {
                        if r["marginMode"] == "isolated" {
                            a.isolated.insert(item.id.clone());
                        }
                        let price = |key: &str| -> Result<Option<D>> {
                            if r[key].is_null() || r[key] == "" {
                                return Ok(None);
                            }
                            Ok(Some(crate::book::number(&s(&r[key]))?))
                        };
                        a.stops.insert(
                            item.id.clone(),
                            (price("takeProfitPrice")?, price("stopLossPrice")?),
                        );
                    }
                    if !matches!(side.as_str(), "long" | "short") || item.id.is_empty() {
                        a.incomplete = true;
                    }
                    a.exposure.push(Exposure {
                        id: item.id.clone(),
                        market: format!("0:{instrument}"),
                        qty: qty.abs(),
                        long: side == "long",
                    });
                    a.positions.push(item);
                } else if kind == 1 {
                    if !server {
                        item.id = format!("{instrument}|{}", item.id);
                    }
                    a.orders.push(item)
                } else {
                    if server {
                        a.fills.extend(Fill::simulated(r, &item.market, false));
                    }
                    let detail = order_receipt(r, server, &instrument, &item.id, &item.caption);
                    item.id = format!("{}|{}", instrument, item.id);
                    a.history_time
                        .insert(item.id.clone(), spot::time(r, server));
                    item.detail.push_str(" · 详情");
                    a.receipts.insert(item.id.clone(), detail);
                    a.history.push(item);
                }
            }
        }
        self.spot_snapshot(&mut a);
        a.history.sort_by_key(|item| {
            std::cmp::Reverse(a.history_time.get(&item.id).copied().unwrap_or_default())
        });
        Ok(a)
    }
    pub fn execute(&self, op: &Operation, client_id: &str, submitted: &mut bool) -> Result<()> {
        self.execute_inner(op, client_id, submitted, None)
    }
    pub(crate) fn execute_inner(
        &self,
        op: &Operation,
        client_id: &str,
        submitted: &mut bool,
        guard: Option<&Protection>,
    ) -> Result<()> {
        self.send_order(op, client_id, submitted, guard, None)
            .map(|_| ())
    }
    pub(crate) fn send_order(
        &self,
        op: &Operation,
        client_id: &str,
        submitted: &mut bool,
        guard: Option<&Protection>,
        before_post: Option<&dyn Fn() -> Result<()>>,
    ) -> Result<String> {
        op.check_market()?;
        ensure!(self.writable, "只读模式。交易需要单向持仓和交易权限");
        if let Some(g) = guard {
            let Operation::Open(o) = op else {
                bail!("自动交易只允许开仓")
            };
            g.check(o)?;
        }
        if let Operation::Spot { order, sell } = op {
            ensure!(
                guard.is_none() && before_post.is_none(),
                "现货只支持手动确认"
            );
            return self.submit_spot(order, *sell, client_id, submitted);
        }
        if self.mode == 1 {
            let (url, body) = match op {
                Operation::Open(o) => {
                    ensure!(
                        o.kind == Kind::Swap && o.market.starts_with("0:"),
                        "服务器模式仅支持 OKX 合约"
                    );
                    (
                        "/orders".into(),
                        json!({"mode":"simulation","symbol":&o.market[2..],"side":if o.long{"long"}else{"short"},
                    "action":"open","orderType":if o.limit.is_some(){"limit"}else{"market"},"qty":o.qty,"leverage":o.leverage,"highLeverage":o.high_leverage,
                    "marginMode":if o.cross{"cross"}else{"isolated"},"price":o.limit,"takeProfitPrice":o.tp,"stopLossPrice":o.sl}),
                    )
                }
                Operation::Close(id, q) => (
                    format!("/positions/{}/close", encoded(id)),
                    json!({"mode":"simulation","qty":q}),
                ),
                Operation::Cancel(id) => (
                    format!("/orders/{}/cancel", encoded(id)),
                    json!({"mode":"simulation"}),
                ),
                Operation::Stops(id, tp, sl) => {
                    ensure!(
                        !id.is_empty() && !matches!(id.as_str(), "." | ".."),
                        "持仓已关闭"
                    );
                    let data = self.tokens.as_ref().context("请重新登录")?.put_risk(
                        &self.endpoint,
                        id,
                        json!({"takeProfitPrice":tp,"stopLossPrice":sl}),
                    )?;
                    ensure!(
                        data["id"] == id.as_str() || data["positionId"] == id.as_str(),
                        "服务未返回成功状态"
                    );
                    return Ok(String::new());
                }
                Operation::Margin(id, value) => (
                    format!("/positions/{}/margin", encoded(id)),
                    json!({"mode":"simulation","amount":value}),
                ),
                _ => return Ok(String::new()),
            };
            if let (Some(g), Operation::Open(o)) = (guard, op) {
                let account = self.account()?;
                ensure!(
                    !account
                        .positions
                        .iter()
                        .chain(&account.orders)
                        .any(|it| it.title == o.market[2..]),
                    "存在持仓或委托"
                );
                g.check(o)?;
            }
            if let Some(check) = before_post {
                check()?;
                *submitted = true;
            }
            let result = self.call(&url, Some(body))?;
            return Ok(format!("服务器模拟已应答 {}", s(&result["id"])));
        }
        let (route, body) = match op {
            Operation::Open(o) => {
                ensure!(
                    o.kind == Kind::Swap
                        && o.market.starts_with("0:")
                        && !o.high_leverage
                        && o.leverage <= 50
                        && (guard.is_some() || (o.tp.is_none() && o.sl.is_none())),
                    "交易所直连仅支持 OKX 永续，止盈止损请在交易所配置"
                );
                let instrument = &o.market[2..];
                let margin = if o.cross { "cross" } else { "isolated" };
                let leverage = self.call(
                    &format!(
                        "/api/v5/account/leverage-info?instId={}&mgnMode={margin}",
                        encoded(instrument)
                    ),
                    None,
                )?;
                ensure!(
                    dec(&leverage[0]["lever"]) == D::from(o.leverage),
                    "请将杠杆设置为交易所现有倍数"
                );
                let active = self.call(
                    &format!("/api/v5/account/positions?instId={}", encoded(instrument)),
                    None,
                )?;
                ensure!(
                    !active.as_array().context("持仓数据缺失")?.iter().any(|p| {
                        let q = dec(&p["pos"]);
                        !q.is_zero() && (guard.is_some() || (q > D::ZERO) != o.long)
                    }),
                    "存在反向持仓，请先平仓"
                );
                let mut data = json!({"instId":instrument,"tdMode":margin,"clOrdId":client_id,"sz":o.qty.to_string(),
                    "side":if o.long{"buy"}else{"sell"},"ordType":if o.limit.is_some(){"limit"}else{"market"}});
                if let Some(px) = o.limit {
                    data["px"] = json!(px.to_string());
                }
                if let Some(g) = guard {
                    let pending = self.call(
                        &format!(
                            "/api/v5/trade/orders-pending?instId={}",
                            encoded(instrument)
                        ),
                        None,
                    )?;
                    ensure!(
                        pending.as_array().is_some_and(Vec::is_empty),
                        "有挂单或无法核实订单，已停止自动开仓"
                    );
                    let (last, tick) = crate::market::protection_quote(instrument, o.qty)?;
                    data["attachAlgoOrds"] = g.attached(o, last, tick)?;
                }
                ("/api/v5/trade/order", data)
            }
            Operation::Close(value, size) => {
                let parts: Vec<_> = value.split('|').collect();
                ensure!(parts.len() == 4, "持仓已更新");
                let original = parts[2].parse::<D>()?;
                let qty = size.unwrap_or(original.abs());
                ensure!(qty > D::ZERO && qty <= original.abs(), "请核对平仓张数");
                (
                    "/api/v5/trade/order",
                    json!({"instId":parts[0],"tdMode":parts[1],"reduceOnly":true,"ordType":"market",
                    "clOrdId":client_id,"sz":qty.to_string(),"side":if original>D::ZERO{"sell"}else{"buy"}}),
                )
            }
            Operation::Cancel(value) => {
                let (sym, id) = value.split_once('|').context("订单标识无效")?;
                (
                    "/api/v5/trade/cancel-order",
                    json!({"instId":sym,"ordId":id}),
                )
            }
            _ => bail!("请在交易所管理保证金"),
        };
        if let (Some(g), Operation::Open(o)) = (guard, op) {
            g.check(o)?;
        }
        if let Some(check) = before_post {
            check()?;
        }
        *submitted = true;
        let result = self.call(route, Some(body))?;
        ensure!(
            result[0]["sCode"] == "0" && !s(&result[0]["ordId"]).is_empty(),
            "未获交易所成功回报"
        );
        Ok(format!("OKX sCode=0 · ordId={}", s(&result[0]["ordId"])))
    }
    pub fn find_order(&self, id: &str, market: &str) -> Result<bool> {
        ensure!(self.mode >= 2, "仅用于 OKX 直连");
        let list = self.call(
            &format!(
                "/api/v5/trade/order?instId={}&clOrdId={}",
                encoded(market),
                encoded(id)
            ),
            None,
        )?;
        Ok(s(&list[0]["clOrdId"]) == id)
    }
}

#[cfg(test)]
mod ai_tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn protected_long_and_short_attach_only_complete_tick_aligned_brackets() {
        let mut g = Protection {
            remote: None,
            cancelled: Default::default(),
            tp: D::from(2),
            sl: D::ONE,
            reference: D::from(100),
            expires: Instant::now() + Duration::from_secs(5),
            until: crate::book::now() + 30,
        };
        for long in [true, false] {
            let mut o = Order {
                market: "0:BTC-USDT-SWAP".into(),
                kind: Kind::Swap,
                leverage: 2,
                qty: D::ONE,
                long,
                tp: Some(D::new(if long { 1022 } else { 978 }, 1)),
                sl: Some(D::new(if long { 988 } else { 1012 }, 1)),
                ..Default::default()
            };
            let data = g.attached(&o, D::from(100), D::ONE).unwrap();
            assert_eq!(data[0]["tpTriggerPx"], if long { "102" } else { "98" });
            assert_eq!(data[0]["slTriggerPx"], if long { "99" } else { "101" });
            assert_eq!(data[0]["slOrdPx"], "-1");
            assert!(g.attached(&o, D::from(100), D::from(5)).is_err());
            assert!(g.attached(&o, D::from(104), D::ONE).is_err());
            g.cancelled
                .store(true, std::sync::atomic::Ordering::Release);
            assert!(g.check(&o).is_err());
            g.cancelled
                .store(false, std::sync::atomic::Ordering::Release);
            o.sl = None;
            assert!(g.check(&o).is_err());
        }
        g.until = crate::book::now();
        let order = Order {
            market: "0:BTC-USDT-SWAP".into(),
            leverage: 1,
            qty: D::ONE,
            tp: Some(D::from(102)),
            sl: Some(D::from(99)),
            ..Default::default()
        };
        assert!(g.check(&order).is_err());
    }
    #[test]
    fn account_scopes_are_distinct_and_fail_closed() {
        let mut s = Session {
            mode: 2,
            endpoint: OKX.into(),
            key: String::new(),
            secret: String::new(),
            pass: String::new(),
            writable: false,
            account_id: "A".into(),
            tokens: None,
        };
        let demo = s.ai_identity().unwrap();
        s.mode = 3;
        let live = s.ai_identity().unwrap();
        assert_ne!(demo, live);
        s.account_id = "B".into();
        assert_ne!(live, s.ai_identity().unwrap());
        s.account_id.clear();
        assert!(s.ai_identity().is_err());
        assert!(s.execute(&Operation::Sync, "", &mut false).is_err());
    }
}
