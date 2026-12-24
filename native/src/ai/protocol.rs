use super::Profile;
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Api {
    Chat,
    Claude,
    Gemini,
}
fn build(p: &Profile, text: &str) -> Result<(Api, ureq::Request, Value)> {
    p.validate()?;
    let base = p.base.trim_end_matches('/');
    let messages = json!([{"role":"user","content":text}]);
    let (api, path, body) = match p.provider {
        1 => (
            Api::Claude,
            "messages".into(),
            json!({"model":p.name,"messages":messages,"max_tokens":4096,"stream":true}),
        ),
        2 => {
            let name = p.name.strip_prefix("models/").unwrap_or(&p.name);
            ensure!(
                !name.contains(['/', ':']) && !name.is_empty(),
                "Gemini 模型名无效"
            );
            (
                Api::Gemini,
                format!("models/{name}:streamGenerateContent?alt=sse"),
                json!({"contents":[{"role":"user","parts":[{"text":text}]}]}),
            )
        }
        _ => (
            Api::Chat,
            "chat/completions".into(),
            json!({"model":p.name,"messages":messages,"stream":true}),
        ),
    };
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(45))
        .timeout(Duration::from_secs(110))
        .build();
    let req = agent
        .post(&format!("{base}/{path}"))
        .set("Accept", "text/event-stream")
        .set("Content-Type", "application/json");
    let req = match api {
        Api::Claude => req
            .set("x-api-key", &p.key)
            .set("anthropic-version", "2023-06-01"),
        Api::Gemini => req.set("x-goog-api-key", &p.key),
        Api::Chat if p.key.is_empty() => req,
        Api::Chat => req.set("Authorization", &format!("Bearer {}", p.key)),
    };
    Ok((api, req, body))
}
fn error(status: u16, body: &str) -> anyhow::Error {
    let s = body.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    // Never return raw upstream errors. They may echo keys, prompts or account data.
    let msg = if status == 401
        || has(&[
            "invalid_api_key",
            "authentication_error",
            "api_key_invalid",
            "invalid api key",
            "api key not valid",
            "invalid x-api-key",
            "invalid_authentication",
            "auth_error",
            "密钥错误",
        ]) {
        "API Key 无效或已过期，请重新填写"
    } else if status == 402
        || has(&[
            "insufficient_quota",
            "insufficient balance",
            "insufficient_balance",
            "credit balance",
            "billing",
            "余额不足",
            "额度耗尽",
            "欠费",
            "exceeded your current quota",
            "quota_exhausted",
        ])
    {
        "模型额度已耗尽或余额不足，请检查账单"
    } else if status == 403 || has(&["permission_denied", "permission_error"]) {
        "禁止访问，请检查账号权限、地区和模型权限"
    } else if status == 429
        || has(&[
            "rate_limit",
            "resource_exhausted",
            "too many requests",
            "频率限制",
        ])
    {
        "请求过于频繁，已限流，请稍后重试"
    } else if (300..400).contains(&status) {
        "已拒绝重定向，请核对 BaseURL"
    } else if status == 404 {
        "找不到模型或接口，请检查 BaseURL 和模型名称"
    } else if status >= 500 {
        "模型服务暂时不可用，请稍后重试"
    } else {
        "模型调用失败，请核对模型名称、地址和请求权限"
    };
    if status > 0 {
        anyhow!("HTTP {status} · {msg}")
    } else {
        anyhow!(msg)
    }
}
const NETWORK: &str = "网络连接失败或超时，请检查网络、地址和证书";
const FORMAT: &str = "模型返回格式异常，已停止处理";
const INCOMPLETE: &str = "响应中断或被截断，未获得完整分析";
const MAX: usize = 2 * 1024 * 1024;
pub fn request(
    p: &Profile,
    text: &str,
    cancel: &AtomicBool,
    emit: impl FnMut(&str),
) -> Result<String> {
    let (api, req, body) = build(p, text)?;
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    let response = match req.send_json(body) {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(_) => bail!(NETWORK),
    };
    let status = response.status();
    if !(200..300).contains(&status) {
        let mut raw = String::new();
        let _ = response.into_reader().take(32768).read_to_string(&mut raw);
        return Err(error(status, &raw));
    }
    let json = response.content_type().contains("json");
    parse(api, response.into_reader(), json, cancel, emit)
}
#[derive(Default)]
struct Output {
    text: String,
    finished: bool,
    stop: bool,
}
impl Output {
    fn event(
        &mut self,
        api: Api,
        raw: &str,
        plain: bool,
        emit: &mut impl FnMut(&str),
    ) -> Result<()> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(());
        }
        if raw == "[DONE]" {
            ensure!(api == Api::Chat, FORMAT);
            self.finished = true;
            return Ok(());
        }
        let v: Value = serde_json::from_str(raw).map_err(|_| anyhow!(FORMAT))?;
        if !v["error"].is_null()
            || v["type"] == "error"
            || v["base_resp"]["status_code"]
                .as_i64()
                .is_some_and(|n| n != 0)
        {
            return Err(error(
                v["error"]["code"]
                    .as_u64()
                    .and_then(|n| n.try_into().ok())
                    .unwrap_or(0),
                raw,
            ));
        }
        let mut append = |part: &Value| -> Result<()> {
            if let Some(s) = part.as_str().filter(|s| !s.is_empty()) {
                ensure!(self.text.len() + s.len() <= 65536, "分析结果过长，已停止");
                self.text.push_str(s);
                emit(s);
            }
            Ok(())
        };
        match api {
            Api::Chat => {
                let c = &v["choices"][0];
                ensure!(
                    c["delta"]["tool_calls"].is_null() && c["message"]["tool_calls"].is_null(),
                    FORMAT
                );
                append(&c[if plain { "message" } else { "delta" }]["content"])?;
                if let Some(reason) = c["finish_reason"].as_str() {
                    ensure!(reason == "stop", INCOMPLETE);
                    self.stop = true;
                }
            }
            Api::Claude => {
                if plain {
                    for item in v["content"].as_array().ok_or_else(|| anyhow!(FORMAT))? {
                        if item["type"] == "text" {
                            append(&item["text"])?;
                        }
                    }
                } else if v["type"] == "content_block_delta" && v["delta"]["type"] == "text_delta" {
                    append(&v["delta"]["text"])?;
                } else if v["type"] == "message_stop" {
                    self.finished = true;
                }
                if let Some(reason) = v[if plain { "stop_reason" } else { "delta" }]
                    .as_str()
                    .or_else(|| v["delta"]["stop_reason"].as_str())
                {
                    ensure!(matches!(reason, "end_turn" | "stop_sequence"), INCOMPLETE);
                    self.stop = true;
                }
            }
            Api::Gemini => {
                let c = &v["candidates"][0];
                ensure!(
                    v["promptFeedback"]["blockReason"].is_null(),
                    "内容被服务商拒绝"
                );
                if let Some(parts) = c["content"]["parts"].as_array() {
                    for item in parts {
                        if item["thought"] != true {
                            append(&item["text"])?;
                        }
                    }
                }
                if let Some(reason) = c["finishReason"].as_str() {
                    ensure!(reason == "STOP", INCOMPLETE);
                    self.stop = true;
                    self.finished = true;
                }
            }
        }
        Ok(())
    }
}
fn parse(
    api: Api,
    input: impl Read,
    plain: bool,
    cancel: &AtomicBool,
    mut emit: impl FnMut(&str),
) -> Result<String> {
    let mut reader = BufReader::new(input.take((MAX + 1) as u64));
    let mut out = Output::default();
    let mut data = String::new();
    if plain {
        reader
            .read_to_string(&mut data)
            .map_err(|_| anyhow!(NETWORK))?;
        ensure!(data.len() <= MAX, "模型响应过大");
        out.event(api, &data, true, &mut emit)?;
        out.finished = true;
    } else {
        let mut total = 0;
        let mut line = String::new();
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            line.clear();
            let n = reader.read_line(&mut line).map_err(|_| anyhow!(NETWORK))?;
            total += n;
            ensure!(total <= MAX, "模型响应过大");
            let s = line.trim_end_matches(['\r', '\n']);
            if s.is_empty() {
                out.event(api, &data, false, &mut emit)?;
                data.clear();
                if n == 0 || out.finished {
                    break;
                }
            } else if let Some(value) = s.strip_prefix("data:") {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(value.strip_prefix(' ').unwrap_or(value));
            }
        }
    }
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    ensure!(out.finished && out.stop, INCOMPLETE);
    ensure!(!out.text.trim().is_empty(), "模型未返回分析文字");
    Ok(out.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nine_providers_send_only_their_auth_headers() {
        for (i, (label, base, name)) in crate::ai::PROVIDERS[..crate::ai::LOCAL].iter().enumerate()
        {
            let mut p = Profile {
                alias: label.to_string(),
                provider: i,
                base: base.to_string(),
                name: name.to_string(),
                key: "model-test-key".into(),
            };
            let (_, req, body) = build(&p, "prompt").unwrap();
            assert!(req.url().starts_with(base) && !req.url().contains(&p.key));
            assert!(!body.to_string().contains(&p.key));
            assert_eq!(req.header("x-goog-api-key").is_some(), i == 2);
            assert_eq!(req.header("x-api-key").is_some(), i == 1);
            assert_eq!(req.header("Authorization").is_some(), i != 1 && i != 2);
            match i {
                1 => {
                    assert!(req.url().ends_with("/messages"));
                    assert_eq!(req.header("anthropic-version"), Some("2023-06-01"));
                    assert!(body["max_tokens"].is_number());
                }
                2 => {
                    assert!(req.url().ends_with(":streamGenerateContent?alt=sse"));
                    assert_eq!(body["contents"][0]["parts"][0]["text"], "prompt");
                }
                _ => {
                    assert!(req.url().ends_with("/chat/completions"));
                    assert_eq!(req.header("Authorization"), Some("Bearer model-test-key"));
                    assert_eq!(body["messages"][0]["content"], "prompt");
                    assert_eq!(body["stream"], true);
                }
            }
            for bad in [
                "http://example.org",
                "https://name@host.cn",
                "https://host.cn/v1?key=1",
                "https://host.cn/#url",
            ] {
                p.base = bad.into();
                assert!(build(&p, "prompt").is_err());
            }
        }
    }
    #[test]
    fn stream_protocols_ignore_reasoning_and_preserve_chunks() {
        for (api, events) in [
            (
                Api::Chat,
                vec![
                    json!({"choices":[{"delta":{"content":"行","reasoning_content":"ignore"}}]}),
                    json!({"choices":[{"delta":{"content":"情"},"finish_reason":"stop"}]}),
                ],
            ),
            (
                Api::Claude,
                vec![
                    json!({"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"ignore"}}),
                    json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"行"}}),
                    json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"情"}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                    json!({"type":"message_stop"}),
                ],
            ),
            (
                Api::Gemini,
                vec![
                    json!({"candidates":[{"content":{"parts":[{"thought":true,"text":"ignore"},{"text":"行"}]}}]}),
                    json!({"candidates":[{"content":{"parts":[{"text":"情"}]},"finishReason":"STOP"}]}),
                ],
            ),
        ] {
            let mut bytes = String::from(": ping\r\n\r\n");
            for v in events {
                bytes.push_str(&format!("event: message\r\ndata: {v}\r\n\r\n"));
            }
            if api == Api::Chat {
                bytes.push_str("data: [DONE]\n\n");
            }
            let mut out = Vec::new();
            assert_eq!(
                parse(api, bytes.as_bytes(), false, &AtomicBool::new(false), |s| {
                    out.push(s.to_owned())
                })
                .unwrap(),
                "行情"
            );
            assert_eq!(out, ["行", "情"]);
            assert!(parse(api, bytes.as_bytes(), false, &AtomicBool::new(true), |_| {}).is_err());
        }
    }
    #[test]
    fn no_truncated_or_blocked_answer_can_trade() {
        let good = r#"{"choices":[{"message":{"content":"hello"},"finish_reason":"stop"}]}"#;
        let run = |s: &str, json| {
            parse(
                Api::Chat,
                s.as_bytes(),
                json,
                &AtomicBool::new(false),
                |_| {},
            )
        };
        assert_eq!(run(good, true).unwrap(), "hello");
        assert!(run(&good.replace("stop", "length"), true).is_err());
        for raw in ["data: {}\n\n","data: [DONE]\n\n","data: invalid\n\n","data: {\"choices\":[{\"delta\":{\"content\":\"LONG\"},\"finish_reason\":\"stop\"}]}\n\n","data: {\"error\":{\"message\":\"insufficient_quota\"}}\n\n"]{assert!(run(raw,false).is_err());}
    }
    #[test]
    fn chinese_errors_never_echo_keys_or_payloads() {
        for (code, desc, expect) in [
            (401, "", "API Key"),
            (403, "", "禁止访问"),
            (429, "", "限流"),
            (429, "insufficient_quota", "额度"),
            (402, "", "余额"),
            (400, "API key not valid", "API Key"),
            (503, "", "不可用"),
            (302, "", "重定向"),
        ] {
            let e = error(code, &format!("secret-body {desc}")).to_string();
            assert!(e.contains(expect) && !e.contains("secret-body"));
        }
    }
}

#[cfg(test)]
#[test]
fn actual_loopback_request_streams_data_without_a_cloud_key() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut p = Profile {
        alias: "local".into(),
        provider: crate::ai::LOCAL,
        key: "".into(),
        base: format!("http://{}/v1", listener.local_addr().unwrap()),
        name: "model:1b".into(),
    };
    let worker = std::thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        let mut reader = BufReader::new(&peer);
        let mut header = String::new();
        while !header.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut header).unwrap() > 0);
        }
        assert!(header.starts_with("POST /v1/chat/completions "));
        assert!(!header.to_ascii_lowercase().contains("authorization:"));
        let len = header
            .to_ascii_lowercase()
            .lines()
            .find_map(|l| {
                l.strip_prefix("content-length: ")
                    .and_then(|s| s.parse::<usize>().ok())
            })
            .unwrap();
        let mut bytes = vec![0; len];
        reader.read_exact(&mut bytes).unwrap();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["messages"][0]["content"], "行情测试");
        write!(
            peer,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        for (s, finish) in [("本机", Value::Null), ("分析", json!("stop"))] {
            let chunk = json!({"choices":[{"delta":{"content":s},"finish_reason":finish}]});
            write!(peer, "data: {chunk}\n\n").unwrap();
        }
        write!(peer, "data: [DONE]\n\n").unwrap();
    });
    let mut tokens = vec![];
    assert_eq!(
        request(&p, "行情测试", &AtomicBool::new(false), |s| tokens
            .push(s.to_owned()))
        .unwrap(),
        "本机分析"
    );
    assert_eq!(tokens, ["本机", "分析"]);
    worker.join().unwrap();
    for base in [
        "http://example.com",
        "http://127.0.0.1.example.com",
        "http://127.0.0.1@other.example",
        "https://example.org",
        "http://192.168.1.27:11434/v1",
    ] {
        p.base = base.into();
        assert!(p.validate().is_err());
    }
}
