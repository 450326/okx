//! Only fresh market data may mark or fill paper positions. No broker endpoints.
pub(crate) mod catalog;
mod china;
mod feeds;
pub(crate) mod live;
pub(crate) mod settle;
use crate::book::fmt;
use anyhow::{ensure, Result};
pub(crate) use feeds::fetch;
use rust_decimal::Decimal as D;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Venue {
    #[default]
    Deribit,
    Taifex,
    Cme,
    Massive,
    China,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Product {
    #[default]
    Future,
    Call,
    Put,
}
impl Product {
    pub fn title(self) -> &'static str {
        match self {
            Self::Future => "期货",
            Self::Call => "看涨",
            Self::Put => "看跌",
        }
    }
}
impl Venue {
    pub fn name(self) -> &'static str {
        match self {
            Self::Deribit => "Deribit",
            Self::Taifex => "TAIFEX",
            Self::Cme => "CME",
            Self::Massive => "Massive",
            Self::China => "CN",
        }
    }
    pub fn unit(self) -> &'static str {
        match self {
            Self::Deribit => "USDC",
            Self::Taifex => "TWD",
            Self::China => "CNY",
            _ => "USD",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    pub venue: Venue,
    pub symbol: String,
    pub root: String,
    pub product: Product,
    pub strike: D,
    pub expiry: i64,
    pub face: D,
    pub price: D,
    // Units of quote currency per simulated USDT. USD and USDC use par.
    pub fx: D,
    pub at: i64,
}
pub fn valid_symbol(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b":-._".contains(&c))
}
pub fn valid_record(s: &str) -> bool {
    s.strip_prefix("D:")
        .and_then(|s| s.split_once(':'))
        .is_some_and(|(v, t)| {
            matches!(v, "Deribit" | "TAIFEX" | "CME" | "Massive" | "CN") && valid_symbol(t)
        })
}
pub fn clock(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
const BAD: &str = "合约规格或报价无效";
pub(crate) fn valid_price(v: D) -> bool {
    v > D::ZERO && v <= D::from(100_000_000) && v.scale() <= 12
}
impl Quote {
    pub fn key(&self) -> String {
        format!("D:{}:{}", self.venue.name(), self.symbol)
    }
    pub fn same_spec(&self, o: &Self) -> bool {
        self.venue == o.venue
            && self.symbol == o.symbol
            && self.product == o.product
            && self.root == o.root
            && self.strike == o.strike
            && self.face == o.face
            && self.expiry == o.expiry
    }
    pub fn desc(&self) -> String {
        if self.venue == Venue::China {
            return china::description(self);
        }
        if self.product == Product::Future {
            format!("{} · 期货", self.root)
        } else {
            format!(
                "{} · {} {}",
                self.root,
                self.product.title(),
                fmt(self.strike, 8)
            )
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            valid_symbol(&self.symbol)
                && valid_symbol(&self.root)
                && self.at >= 1_500_000_000
                && self.at < self.expiry
                && self.expiry < 4_102_444_800
                && valid_price(self.price)
                && self.face >= D::new(1, 8)
                && self.face <= D::from(1_000_000)
                && self.face.scale() <= 8
                && if self.product == Product::Future {
                    self.strike.is_zero()
                } else {
                    valid_price(self.strike)
                },
            BAD
        );
        ensure!(
            if self.venue == Venue::China {
                (D::from(3)..=D::from(15)).contains(&self.fx) && self.fx.scale() <= 12
            } else if self.venue == Venue::Taifex {
                (D::from(10)..=D::from(100)).contains(&self.fx) && self.fx.scale() <= 12
            } else {
                self.fx == D::ONE
            },
            BAD
        );
        ensure!(
            match self.venue {
                Venue::China => china::valid_spec(self),
                Venue::Cme =>
                    self.product == Product::Future && feeds::us_face(&self.root) == Some(self.face),
                Venue::Massive if self.product == Product::Future =>
                    feeds::us_face(&self.root) == Some(self.face),
                Venue::Massive => self.face == D::from(100),
                Venue::Taifex => feeds::tw_face(&self.root, self.product) == Some(self.face),
                Venue::Deribit =>
                    !self.symbol.contains("PERPETUAL")
                        && self.symbol.starts_with(&format!("{}_USDC-", self.root)),
            },
            BAD
        );
        Ok(())
    }
    pub fn current(&self, now: i64) -> Result<()> {
        self.validate()?;
        ensure!(now < self.expiry, "已到期，等待自动结算");
        ensure!(
            (now - 3..=now + 1).contains(&self.at),
            "等待实时行情，旧报价不可成交"
        );
        Ok(())
    }
    fn snapshot(&self, now: i64) -> Result<()> {
        self.validate()?;
        let age = match self.venue {
            Venue::Deribit => 300,
            Venue::Taifex | Venue::China => 7 * 86400,
            _ => 4 * 86400,
        };
        ensure!(now < self.expiry, "合约已到期，等待自动结算");
        ensure!(
            self.at <= now + 60 && self.at >= now - age,
            "报价过期，请刷新行情"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
