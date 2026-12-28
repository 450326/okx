//! Server account features. A Session never forwards exchange credentials to these routes.
use crate::{
    book::fmt,
    market::{client, encoded, response, s},
    session::{base, Item, Session},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value as V};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use zeroize::{ZeroizeOnDrop, Zeroizing};

#[derive(ZeroizeOnDrop)]
struct Credentials {
    access: String,
    refresh: String,
    #[zeroize(skip)]
    renew_at: Instant,
}

impl Credentials {
    fn parse(data: &V) -> Result<Self> {
        let ttl = data["expiresIn"]
            .as_u64()
            .filter(|v| *v > 0)
            .context("登录未返回凭证")?;
        let access = s(&data["accessToken"]);
        let refresh = s(&data["refreshToken"]);
        ensure!(!access.is_empty() && !refresh.is_empty(), "登录未返回凭证");
        Ok(Self {
            access,
            refresh,
            renew_at: Instant::now() + Duration::from_secs(ttl.min(86400) - 30.min(ttl / 2)),
        })
    }
}

pub(crate) struct Tokens {
    credentials: Mutex<Credentials>,
    expired: AtomicBool,
}

impl Tokens {
    pub fn new(data: &V) -> Result<Self> {
        Ok(Self {
            credentials: Mutex::new(Credentials::parse(data)?),
            expired: AtomicBool::new(false),
        })
    }
    pub fn expired(&self) -> bool {
        self.expired.load(Ordering::Acquire)
    }
    pub fn request(&self, base: &str, path: &str, body: Option<V>) -> Result<V> {
        self.send(
            base,
            if body.is_some() { "POST" } else { "GET" },
            path,
            body,
        )
    }
    pub fn put_risk(&self, base: &str, id: &str, body: V) -> Result<V> {
        self.send(
            base,
            "PUT",
            &format!("/positions/{}/risk", encoded(id)),
            Some(body),
        )
    }
    fn send(&self, base: &str, method: &str, path: &str, body: Option<V>) -> Result<V> {
        // Serialize refresh and logout with requests from cloned sessions. Never replay writes.
        let mut tokens = self
            .credentials
            .lock()
            .map_err(|_| anyhow::anyhow!("请重新登录"))?;
        ensure!(!self.expired(), "请重新登录");
        if Instant::now() >= tokens.renew_at {
            let data = post(base, "refresh", json!({"refreshToken":tokens.refresh}));
            if data.as_ref().is_err_and(unauthorized) {
                self.expired.store(true, Ordering::Release);
            }
            *tokens = Credentials::parse(&data?)?;
        }
        let logout = path == "/auth/logout";
        let payload = if logout {
            Some(json!({"refreshToken":tokens.refresh}))
        } else {
            body
        };
        let request = client()
            .request(method, &format!("{base}{path}"))
            .set("Authorization", &format!("Bearer {}", tokens.access))
            .set("X-Simulation-Overlay", "1");
        let result = response(request, payload.map(|v| v.to_string()).as_deref());
        if logout || (!path.starts_with("/auth/2fa/") && result.as_ref().is_err_and(unauthorized)) {
            self.expired.store(true, Ordering::Release);
        }
        checked(result?)
    }
}
fn unauthorized(e: &anyhow::Error) -> bool {
    e.downcast_ref::<crate::market::HttpStatus>()
        .is_some_and(|s| s.0 == 401)
}
fn checked(mut v: V) -> Result<V> {
    ensure!(!v["data"].is_null(), "服务未返回数据");
    Ok(v["data"].take())
}
pub(crate) fn post(base: &str, route: &str, payload: V) -> Result<V> {
    checked(response(
        client().post(&format!("{base}/auth/{route}")),
        Some(&payload.to_string()),
    )?)
}

pub(crate) enum Reply {
    Form(i32, &'static str),
    Listing(i32, Vec<Item>, Option<u64>),
    Profile(String, bool, bool, bool),
    Setup(Zeroizing<String>),
    Reset,
    Done(&'static str),
}
fn token(input: &str, key: &str) -> Result<String> {
    let raw = input.trim();
    let value = if let Ok(link) = url::Url::parse(raw) {
        link.query_pairs()
            .find(|(k, _)| k == key)
            .context("请填写邮件中的令牌")?
            .1
            .into_owned()
    } else {
        raw.to_owned()
    };
    ensure!(
        !value.is_empty() && value.len() <= 512 && !value.contains(char::is_whitespace),
        "请填写邮件中的令牌"
    );
    Ok(value)
}
fn form(step: i32, email: &str, password: &str, code: &str) -> Result<(&'static str, V)> {
    if matches!(step, 1 | 3) {
        ensure!(email.contains('@'), "请填写有效邮箱");
    }
    if matches!(step, 1 | 4) {
        ensure!(
            password.trim().chars().count() >= 12 && password.chars().count() <= 256,
            "新密码应为 12 到 256 个字符"
        );
    }
    Ok(match step {
        1 => ("register", json!({"email":email,"password":password})),
        2 => ("verify-email", json!({"token":token(code,"verifyToken")?})),
        3 => ("forgot-password", json!({"email":email})),
        4 => (
            "reset-password",
            json!({"token":token(code,"resetToken")?,"password":password}),
        ),
        _ => anyhow::bail!("未知操作"),
    })
}
pub(crate) fn public(
    host: &str,
    step: i32,
    email: &str,
    password: &str,
    code: &str,
) -> Result<Reply> {
    let endpoint = base(host)?;
    if step == 5 {
        let health = checked(response(client().get(&format!("{endpoint}/health")), None)?)?;
        ensure!(
            health["service"] == "okx-futures-backend" && health["status"] == "ok",
            "服务标识不匹配"
        );
        return Ok(Reply::Done("服务器连接正常"));
    }
    let (route, body) = form(step, email, password, code)?;
    let result = post(&endpoint, route, body).map_err(|err| {
        if matches!(step, 1 | 3)
            && err
                .downcast_ref::<crate::market::HttpStatus>()
                .is_some_and(|v| v.0 == 503)
        {
            anyhow::anyhow!("邮件服务暂不可用")
        } else {
            err
        }
    })?;
    if step == 1 && result["verificationRequired"] == false {
        return Ok(Reply::Form(0, "已注册，请登录"));
    }
    let (flag, next, message) = match step {
        1 => ("verificationRequired", 2, "注册成功，请查收验证邮件"),
        2 => ("verified", 0, "邮箱已验证，请登录"),
        3 => ("sent", 4, "如邮箱已注册，请查收重置邮件"),
        _ => ("reset", 0, "密码已重置，请登录"),
    };
    ensure!(result[flag] == true, "服务未返回成功状态");
    Ok(Reply::Form(next, message))
}

fn listing(tab: i32, data: &V) -> Result<Reply> {
    if tab == 2 {
        ensure!(
            data["mode"] == "simulation" && data["source"] == "simulation",
            "服务器没有返回模拟账户，已拒绝"
        );
    }
    let unread = if tab == 1 {
        Some(data["unreadCount"].as_u64().context("未读数量无效")?)
    } else {
        None
    };
    let list = data["list"].as_array().context("服务未返回数据")?;
    let mut items = Vec::new();
    for r in list.iter().take(100) {
        let field = |name: &str| s(&r[name]);
        let money = |name: &str| -> Result<String> {
            Ok(fmt(field(name).parse().context("数据格式不匹配")?, 8))
        };
        let mut item = Item {
            id: field("id"),
            caption: field("createdAt"),
            ..Default::default()
        };
        match tab {
            1 => {
                ensure!(
                    !item.id.is_empty() && r["read"].is_boolean(),
                    "数据格式不匹配"
                );
                item.title = field("title");
                item.detail = field("message");
                item.value = field("severity");
                item.gain = r["read"] == false;
            }
            2 => {
                item.title = format!("{}  {}", field("symbol"), field("type"));
                item.detail = format!("余额  {} USDT", money("balanceAfter")?);
                item.value = format!("{} USDT", money("amount")?);
            }
            3 => {
                let kind = match field("triggerType").as_str() {
                    "liquidation" => "强平",
                    "take_profit" => "止盈",
                    "stop_loss" => "止损",
                    _ => "风险事件",
                };
                item.title = format!("{}  {kind}", field("symbol"));
                item.detail = format!(
                    "触发价  {}  ·  成交价  {}",
                    money("triggerPrice")?,
                    money("executionPrice")?
                );
                item.value = format!("{} USDT", money("realizedPnl")?);
            }
            _ => anyhow::bail!("未知操作"),
        }
        items.push(item);
    }
    Ok(Reply::Listing(tab, items, unread))
}
impl Session {
    pub(crate) fn center(&self, action: &str, arg: &str) -> Result<Reply> {
        ensure!(self.mode == 1, "仅支持模拟账户");
        let get = |path: &str| self.call(path, None);
        let send = |path: &str, body: V| self.call(path, Some(body));
        match action {
            "profile" => {
                let u = get("/auth/me")?;
                let flag = |key: &str| u[key].as_bool().context("数据格式不匹配");
                Ok(Reply::Profile(
                    s(&u["email"]),
                    flag("isGuest")?,
                    flag("twoFactorEnabled")?,
                    flag("emailVerified")?,
                ))
            }
            "setup" => {
                let data = send("/auth/2fa/setup", json!({}))?;
                let secret = Zeroizing::new(s(&data["secret"]));
                ensure!(!secret.is_empty() && secret.len() <= 128, "数据格式不匹配");
                Ok(Reply::Setup(secret))
            }
            "enable" | "disable" => {
                ensure!(
                    arg.len() == 6 && arg.bytes().all(|v| v.is_ascii_digit()),
                    "请填写动态验证码"
                );
                let result = send(&format!("/auth/2fa/{action}"), json!({"code":arg}))?;
                ensure!(
                    result["enabled"] == (action == "enable"),
                    "服务未返回成功状态"
                );
                self.center("profile", "")
            }
            "resend" => {
                let data = send("/auth/resend-verification", json!({}))?;
                ensure!(
                    data["sent"] == true || data["verified"] == true,
                    "服务未返回成功状态"
                );
                Ok(Reply::Done("请检查邮箱验证状态"))
            }
            "reset-server" => {
                ensure!(
                    send("/account/simulation/reset", json!({"confirm":true}))?["reset"] == true,
                    "服务未返回成功状态"
                );
                Ok(Reply::Reset)
            }
            "read" | "read-all" | "inbox" => {
                if action != "inbox" {
                    let route = if action == "read" {
                        ensure!(!arg.is_empty() && !matches!(arg, "." | ".."), "未知操作");
                        format!("/notifications/{}/read", encoded(arg))
                    } else {
                        "/notifications/read-all".into()
                    };
                    ensure!(send(&route, json!({}))?["read"] == true, "通知状态更新失败");
                }
                listing(1, &get("/notifications?limit=50")?)
            }
            "ledger" => listing(2, &get("/account/ledger?mode=simulation")?),
            "events" => listing(3, &get("/risk/events?limit=50")?),
            _ => anyhow::bail!("未知操作"),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn form_payloads_are_separate() {
        assert_eq!(
            form(3, "user@example.com", "never send", "never send")
                .unwrap()
                .1,
            json!({"email":"user@example.com"})
        );
        assert_eq!(
            form(2, "", "", "https://example.org/?verifyToken=A%2BB")
                .unwrap()
                .1,
            json!({"token":"A+B"})
        );
        assert!(form(4, "", "long enough", "https://example.org/?verifyToken=a").is_err());
        assert!(form(1, "x@y", "123", "").is_err());
        assert!(form(1, "x@y", "12345678901", "").is_err());
        assert!(form(1, "x@y", "123456789012", "").is_ok());
        assert!(form(4, "", &"a".repeat(257), "code").is_err());
        assert!(form(6, "x@y", "123456", "").is_err());
    }
    #[test]
    fn inbox_keeps_unread_and_rejects_foreign_ledger() {
        let data = json!({"list":[{"id":"a","read":false,"title":"one"},{"id":"b","read":true,"title":"two"}],"unreadCount":8});
        let Reply::Listing(_, items, Some(count)) = listing(1, &data).unwrap() else {
            panic!()
        };
        assert_eq!(count, 8);
        assert!(items[0].gain && !items[1].gain);
        assert!(listing(2, &json!({"mode":"real","source":"exchange","list":[]})).is_err());
        assert!(listing(
            2,
            &json!({"mode":"simulation","source":"simulation","list":[{"amount":12}]})
        )
        .is_err());
    }

    #[test]
    fn rotates_once_and_never_replays_an_unauthorized_write() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
        };
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}/api/v1", server.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for (route, status, data) in [
                (
                    "POST /api/v1/auth/refresh",
                    200,
                    json!({"accessToken":"next","refreshToken":"rotated","expiresIn":900}),
                ),
                ("GET /api/v1/auth/me", 200, json!({"isGuest":false})),
                ("PUT /api/v1/positions/123/risk", 200, json!({"id":"123"})),
                ("POST /api/v1/auth/logout", 200, json!({"loggedOut":true})),
                ("POST /api/v1/notifications/read-all", 401, json!(null)),
            ] {
                let (mut stream, _) = server.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(route));
                let mut len = 0;
                let mut auth = false;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    let header = line.trim().to_ascii_lowercase();
                    if let Some(value) = header.strip_prefix("content-length: ") {
                        len = value.parse::<usize>().unwrap();
                    }
                    if header == "authorization: bearer next" {
                        auth = true;
                    }
                }
                let mut buf = vec![0; len];
                reader.read_exact(&mut buf).unwrap();
                assert_eq!(auth, !route.ends_with("refresh"));
                if route.ends_with("refresh") {
                    assert_eq!(
                        serde_json::from_slice::<V>(&buf).unwrap(),
                        json!({"refreshToken":"start"})
                    );
                }
                if route.ends_with("logout") {
                    assert_eq!(
                        serde_json::from_slice::<V>(&buf).unwrap(),
                        json!({"refreshToken":"rotated"})
                    );
                }
                if route.ends_with("risk") {
                    assert_eq!(
                        serde_json::from_slice::<V>(&buf).unwrap(),
                        json!({"takeProfitPrice":"10","stopLossPrice":null})
                    );
                }
                let reply = json!({"code":0,"data":data}).to_string();
                write!(stream,"HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: application/json\r\n\r\n{reply}",reply.len()).unwrap();
            }
        });
        let initial = json!({"accessToken":"old","refreshToken":"start","expiresIn":900});
        let tokens = Tokens::new(&initial).unwrap();
        tokens.credentials.lock().unwrap().renew_at = Instant::now();
        tokens.request(&base, "/auth/me", None).unwrap();
        tokens
            .put_risk(
                &base,
                "123",
                json!({"takeProfitPrice":"10","stopLossPrice":null}),
            )
            .unwrap();
        tokens
            .request(&base, "/auth/logout", Some(json!({})))
            .unwrap();
        assert!(tokens.expired());
        let next = Tokens::new(&json!({"accessToken":"next","refreshToken":"new","expiresIn":900}))
            .unwrap();
        assert!(next
            .request(&base, "/notifications/read-all", Some(json!({})))
            .is_err());
        assert!(next.expired());
        assert!(next.request(&base, "/auth/me", None).is_err());
        worker.join().unwrap();
    }
}
