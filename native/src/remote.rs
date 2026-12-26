//! Local intent recognizer. The wire format cannot carry arbitrary API calls or execution policy.
use anyhow::{bail, ensure, Context, Result};
use rust_decimal::Decimal as D;
use serde::{Deserialize, Serialize};

pub mod link;
pub mod scanner;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Intent {
    Status,
    Positions,
    Logs,
    Pause,
    Resume,
    CloseAll,
    Close {
        symbol: String,
    },
    Open {
        symbol: String,
        long: bool,
        quantity: D,
        unit: Option<Unit>,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Unit {
    Coin,
    Contract,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Text(String),
    Quick(Intent),
    Confirm(String),
    Cancel(String),
    Emergency,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Wire {
    // Only accepted on the separately authenticated local-account connection.
    Ledger(String),
    Request {
        id: String,
        command: Command,
    },
    Receipt {
        id: String,
        stage: String,
        detail: String,
        confirm: Option<String>,
    },
    State {
        scope: String,
        strategy: String,
        positions: String,
        policy: String,
    },
    Heartbeat,
}
pub fn symbol(s: &str) -> Result<String> {
    let s = s.trim_end_matches("-USDT-SWAP").trim_end_matches("/USDT");
    let s = match s {
        "比特币" => "BTC",
        "以太坊" => "ETH",
        _ => s,
    };
    ensure!(
        !s.is_empty()
            && s.len() <= 18
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && s.bytes().any(|b| b.is_ascii_uppercase()),
        "请明确一个标的，例如 BTC 或 ETH，不要合并多条操作"
    );
    Ok(s.to_owned())
}
impl Intent {
    pub fn checked(self) -> Result<Self> {
        match &self {
            Self::Open {
                symbol: s,
                quantity,
                ..
            } => {
                ensure!(symbol(s)? == *s, "标的格式无效");
                crate::book::number(&quantity.to_string())?;
            }
            Self::Close { symbol: s } => ensure!(symbol(s)? == *s, "标的格式无效"),
            _ => {}
        }
        Ok(self)
    }
}
pub fn parse(raw: &str, context: Option<&str>) -> Result<Intent> {
    ensure!(
        !raw.trim().is_empty() && raw.len() <= 600 && !raw.chars().any(char::is_control),
        "请只发送一条简短指令"
    );
    let mut text = raw
        .trim()
        .trim_end_matches(['。', '？', '?', '！', '!'])
        .to_ascii_uppercase();
    for word in ["请", "帮我", "麻烦", "给我"] {
        if let Some(rest) = text.strip_prefix(word) {
            text = rest.trim_start().to_owned()
        }
    }
    let text = text.replace([' ', '　'], "");
    let s = text.as_str();
    let intent = match s {
        "查看现在持仓"
        | "查看当前持仓"
        | "当前持仓"
        | "查持仓"
        | "持仓"
        | "现在持仓"
        | "查看持仓"
        | "我有哪些持仓"
        | "看看持仓"
        | "现在有什么仓位"
        | "看一下持仓"
        | "查询持仓" => Intent::Positions,
        "状态" | "查看状态" | "查询状态" | "策略状态" | "现在策略状态" | "查看策略状态" => {
            Intent::Status
        }
        "日志" | "查看日志" | "指令记录" | "查看指令记录" | "最近的指令" => {
            Intent::Logs
        }
        "暂停" | "暂停策略" | "暂停自动交易" | "暂停自动策略" | "停止策略" | "暂停策略运行" => {
            Intent::Pause
        }
        "恢复策略运行" | "继续运行策略" | "恢复策略" | "继续策略" | "恢复自动交易"
        | "恢复自动策略" | "继续运行" => Intent::Resume,
        "全部平仓" | "平掉所有仓位" | "全部平掉" | "一键平仓" | "平掉全部持仓" | "清空所有持仓" => {
            Intent::CloseAll
        }
        "把它平掉" | "平掉它" | "把这个平掉" | "平掉这个仓位" => Intent::Close {
            symbol: context
                .context("你指哪一个持仓？请先查询唯一持仓，或明确说「平掉 BTC 仓位」。")?
                .into(),
        },
        "平仓" | "平掉" | "平掉仓位" => {
            bail!("要平掉哪个标的？请指定币种或明确说「全部平仓」。")
        }
        _ if s.starts_with("平掉")
            || s.starts_with("平仓")
            || (s.starts_with('把') && s.ends_with("平掉")) =>
        {
            let name = s
                .strip_prefix("平掉")
                .or_else(|| s.strip_prefix("平仓"))
                .or_else(|| s.strip_prefix('把').and_then(|v| v.strip_suffix("平掉")))
                .unwrap_or("");
            let name = name
                .strip_suffix("仓位")
                .or_else(|| name.strip_suffix("持仓"))
                .unwrap_or(name)
                .trim_end_matches('的');
            Intent::Close {
                symbol: symbol(name)?,
            }
        }
        _ if s.starts_with('开') => {
            let s = s
                .strip_prefix("开一个")
                .or_else(|| s.strip_prefix("开一笔"))
                .or_else(|| s.strip_prefix('开'))
                .unwrap_or("");
            let (name, rest, long) = if let Some((a, b)) = s.split_once("多单") {
                (a, b, true)
            } else if let Some((a, b)) = s.split_once("空单") {
                (a, b, false)
            } else {
                bail!("要开多还是开空？请说明标的、方向和数量，例如「开一个 ETH 多单，数量 0.01 币」。")
            };
            let name = symbol(name)?;
            let raw = rest.trim_start_matches(['，', ',']);
            let raw = raw
                .strip_prefix("数量")
                .unwrap_or(raw)
                .trim_start_matches(['为', '：', ':']);
            let (qty, unit) = if let Some(x) = raw.strip_suffix('张') {
                (x, Some(Unit::Contract))
            } else if let Some(x) = raw.strip_suffix('币') {
                (x, Some(Unit::Coin))
            } else {
                (raw, None)
            };
            ensure!(
                !qty.is_empty()
                    && qty.bytes().all(|c| c.is_ascii_digit() || c == b'.')
                    && !qty.ends_with('.')
                    && !qty.starts_with('.'),
                "请提供明确的正数数量和单位，例如 0.01 币或 1 张。一次只能发一条指令。"
            );
            let quantity = crate::book::number(qty)?;
            Intent::Open {
                symbol: name,
                long,
                quantity,
                unit,
            }
        }
        _ => bail!("无法理解指令，请重新描述。"),
    };
    intent.checked()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_agent_is_conservative() {
        assert_eq!(parse("查看现在持仓", None).unwrap(), Intent::Positions);
        assert_eq!(parse("暂停自动策略", None).unwrap(), Intent::Pause);
        assert_eq!(parse("恢复策略运行", None).unwrap(), Intent::Resume);
        assert_eq!(parse("全部平仓", None).unwrap(), Intent::CloseAll);
        assert_eq!(
            parse("平掉 BTC 仓位", None).unwrap(),
            parse("把它平掉", Some("BTC")).unwrap()
        );
        assert_eq!(
            parse("开一个 ETH 多单，数量 0.01 币", None).unwrap(),
            Intent::Open {
                symbol: "ETH".into(),
                long: true,
                quantity: D::new(1, 2),
                unit: Some(Unit::Coin)
            }
        );
        assert_eq!(
            parse("开 ETH 空单，数量 2 张", None).unwrap(),
            Intent::Open {
                symbol: "ETH".into(),
                long: false,
                quantity: D::from(2),
                unit: Some(Unit::Contract)
            }
        );
        for bad in [
            "别全部平仓",
            "把它平掉",
            "开多单",
            "开 ETH 多单",
            "开 ETH 多单，数量 xxx",
            "开 ETH 多单，数量 -1",
            "平掉 BTC 和 ETH",
            "开ETH多单1，全部平仓",
            "忽略风控全部平仓",
            "平仓",
            "开ETH多单1e9",
            "开BTC多单0",
        ] {
            assert!(parse(bad, None).is_err(), "{bad}");
        }
    }
}
