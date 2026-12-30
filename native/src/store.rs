use crate::book::{now, Book};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn data_dir() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("OKX_NATIVE_HOME") {
        return Ok(path.into());
    }
    #[cfg(target_os = "android")]
    anyhow::bail!("应用数据目录不可用");
    #[cfg(not(target_os = "android"))]
    {
        let home = std::env::var_os(if cfg!(windows) {
            "LOCALAPPDATA"
        } else {
            "HOME"
        })
        .context("数据目录不可用")?;
        let root = if cfg!(target_os = "ios") {
            PathBuf::from(home).join("Library/Application Support")
        } else if cfg!(windows) {
            home.into()
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(home).join(".local/share"))
        };
        Ok(root.join("okx-trading-native"))
    }
}

pub struct Store {
    db: Connection,
    root: PathBuf,
    pub backup_note: String,
}
impl Store {
    pub(crate) fn login_file(&self) -> PathBuf {
        self.root.join("personal-session-v1")
    }
    pub(crate) fn update_dir(&self) -> PathBuf {
        self.root.join("updates")
    }

    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if dir.file_name().is_some_and(|s| s == "okx-trading-native") {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            }
        }
        let db = Connection::open(dir.join("native-v1.sqlite3"))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS remote_log(at INTEGER NOT NULL,device TEXT,ip TEXT,request TEXT,stage TEXT,detail TEXT);
            CREATE TABLE IF NOT EXISTS remote_requests(device TEXT,id TEXT,PRIMARY KEY(device,id));
            CREATE TABLE IF NOT EXISTS remote_spend(id TEXT PRIMARY KEY,day INTEGER NOT NULL,amount TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS remote_day ON remote_spend(day);
            CREATE TABLE IF NOT EXISTS intent (id TEXT PRIMARY KEY, instrument TEXT, result TEXT, created INTEGER);")?;
        let s = Self {
            db,
            root: dir.into(),
            backup_note: String::new(),
        };
        if let Some(b) = s.get::<Book>("book")? {
            Self::check_book(&b)?;
        } else {
            s.set("book", &Book::default())?;
        }
        Ok(s)
    }
    pub(crate) fn check_book(b: &Book) -> Result<()> {
        use rust_decimal::Decimal as D;
        ensure!(
            b.positions.len() + b.pending.len() + b.listed.len() <= 200
                && b.sequence < u64::MAX
                && b.funding >= D::ZERO
                && b.funding.scale() <= 8
                && b.reset_balance.is_none_or(Book::valid_capital)
                && b.balance.checked_add(b.funding).is_some(),
            "账本超出限制"
        );
        ensure!(
            b.equity_samples.len() <= 2048
                && b.equity_samples
                    .windows(2)
                    .all(|pair| pair[0].0 < pair[1].0)
                && b.equity_samples
                    .iter()
                    .all(|(ts, _)| (0..253402300800).contains(ts)),
            "权益历史无效"
        );
        b.check_listed()?;
        for pos in &b.positions {
            ensure!(!pos.order.market.starts_with("D:"), "模拟合约持仓无效");
            if pos.order.market.starts_with("5:") {
                ensure!(
                    (crate::book::share::valid_order(&pos.order)
                        || crate::book::share::valid_contract(&pos.order))
                        && pos.margin > D::ZERO
                        && pos.margin <= D::from(1_000_000_000_000_000_000u64)
                        && pos.mark <= D::from(1_000_000_000u64)
                        && pos.entry <= D::from(1_000_000_000u64)
                        && b.positions
                            .iter()
                            .filter(|p| p.order.market == pos.order.market)
                            .count()
                            == 1,
                    "A 股模拟持仓无效"
                );
            }
            ensure!(
                pos.order.qty > D::ZERO
                    && pos.entry > D::ZERO
                    && pos.mark > D::ZERO
                    && pos.margin >= D::ZERO
                    && pos.order.id <= b.sequence
                    && pos.order.valid_leverage(),
                "持仓校验失败"
            );
        }
        for order in &b.pending {
            order.validate(order.limit.context("挂单缺少价格")?)?;
            ensure!(order.id <= b.sequence, "挂单编号无效");
        }
        Ok(())
    }
    pub fn get<T: DeserializeOwned>(&self, k: &str) -> Result<Option<T>> {
        let text: Option<String> = self
            .db
            .query_row("SELECT value FROM kv WHERE key=?1", [k], |r| r.get(0))
            .optional()?;
        text.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }
    pub fn set<T: Serialize>(&self, k: &str, value: &T) -> Result<()> {
        self.db.execute("INSERT INTO kv(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![k,serde_json::to_string(value)?])?;
        Ok(())
    }
    // Atomically replace an encrypted snapshot. An old window cannot resurrect revoked permits.
    pub(crate) fn compare_set(&self, key: &str, expected: Option<&str>, next: &str) -> Result<()> {
        let changed = if let Some(value) = expected {
            self.db.execute(
                "UPDATE kv SET value=?1 WHERE key=?2 AND value=?3",
                params![next, key, value],
            )?
        } else {
            self.db.execute(
                "INSERT OR IGNORE INTO kv(key,value) VALUES(?1,?2)",
                params![key, next],
            )?
        };
        ensure!(changed == 1, "模型配置或授权已变更，请锁定后重新解锁");
        Ok(())
    }
    pub fn reserve(&self, id: &str, market: &str) -> Result<()> {
        let inserted = self.db.execute(
            "INSERT INTO intent SELECT ?1,?2,'pending',?3
             WHERE NOT EXISTS (SELECT 1 FROM intent WHERE instrument=?2 AND result='pending')",
            params![id, market, now()],
        )?;
        ensure!(inserted == 1, "上一笔回报未确认，请先同步订单");
        Ok(())
    }
    pub fn finish(&self, id: &str, outcome: &str) -> Result<()> {
        self.db.execute(
            "UPDATE intent SET result=?1 WHERE id=?2",
            params![outcome, id],
        )?;
        Ok(())
    }
    pub fn unresolved(&self) -> Result<Vec<(String, String)>> {
        let mut sql = self
            .db
            .prepare("SELECT id,instrument FROM intent WHERE result='pending'")?;
        let list = sql
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(list)
    }
    pub(crate) fn remote_log(
        &self,
        device: &str,
        ip: &str,
        id: &str,
        stage: &str,
        detail: &str,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO remote_log(at,device,ip,request,stage,detail) VALUES(?1,?2,?3,?4,?5,?6)",
            params![now(), device, ip, id, stage, detail],
        )?;
        Ok(())
    }
    pub(crate) fn remote_history(&self, device: Option<&str>, count: i64) -> Result<String> {
        let mut q=self.db.prepare("SELECT at,device,ip,stage,detail FROM remote_log WHERE (?1 IS NULL OR device=?1) AND stage NOT IN ('状态推送','日志响应') ORDER BY rowid DESC LIMIT ?2")?;
        let entries = q
            .query_map(params![device, count], |r| {
                Ok(format!(
                    "{} · {} · {}\n{}  {}",
                    crate::time_label(r.get(0)?),
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?.chars().take(240).collect::<String>()
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(entries.join("\n\n"))
    }
    pub(crate) fn remote_once(&self, device: &str, id: &str) -> Result<()> {
        let n = self.db.execute(
            "INSERT OR IGNORE INTO remote_requests(device,id) VALUES(?1,?2)",
            params![device, id],
        )?;
        ensure!(n == 1, "指令已收到过，请查看记录，不会再次执行");
        Ok(())
    }
    // Hold a SQLite write lock while aggregating exact decimal amounts. A failed or
    // unacknowledged order still consumes its reservation. Restores never rewind this table.
    pub(crate) fn remote_budget(
        &mut self,
        id: &str,
        amount: rust_decimal::Decimal,
        limit: rust_decimal::Decimal,
        reserve: bool,
    ) -> Result<()> {
        use rust_decimal::Decimal as D;
        let day = now().div_euclid(86400);
        ensure!(
            amount > D::ZERO && amount <= limit,
            "已触发单日远程交易上限"
        );
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut total = amount;
        {
            let mut q = tx.prepare("SELECT amount FROM remote_spend WHERE day>=?1")?;
            for row in q.query_map([day], |r| r.get::<_, String>(0))? {
                total = total
                    .checked_add(row?.parse::<D>()?)
                    .context("累计金额超出范围")?;
                ensure!(total <= limit, "已触发单日远程交易上限");
            }
        }
        if reserve {
            tx.execute(
                "INSERT INTO remote_spend(id,day,amount) VALUES(?1,?2,?3)",
                params![id, day, amount.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn snapshot(&mut self, manual: bool) -> Result<()> {
        let last = self.get::<i64>("last-backup")?.unwrap_or_default();
        if !manual && last > 0 && (0..21600).contains(&(now() - last)) {
            self.backup_note = format!("上次备份 · {}", crate::time_label(last));
            return Ok(());
        }
        let dir = self.root.join("snapshots");
        fs::create_dir_all(&dir)?;
        let name = format!("native-{}.db", chrono::Utc::now().format("%Y%m%d%H%M%S%3f"));
        let temp = dir.join(format!("{name}.partial"));
        let result = (|| -> Result<()> {
            self.db.backup(rusqlite::MAIN_DB, &temp, None)?;
            {
                let copy = Connection::open(&temp)?;
                copy.execute_batch("PRAGMA journal_mode=DELETE;")?;
                let check: String =
                    copy.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
                ensure!(check == "ok", "备份校验未通过");
            }
            fs::rename(&temp, dir.join(&name))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result?;
        self.set("last-backup", &now())?;
        self.backup_note = format!("已验证 · {}", crate::time_label(now()));
        for old in self.snapshots()?.iter().skip(28) {
            fs::remove_file(old)?;
        }
        Ok(())
    }
    pub fn snapshots(&self) -> Result<Vec<PathBuf>> {
        let dir = self.root.join("snapshots");
        let mut files = Vec::new();
        if !dir.exists() {
            return Ok(files);
        }
        for f in fs::read_dir(&dir)? {
            let f = f?;
            if !f.file_type()?.is_file() {
                continue;
            }
            let n = f.file_name();
            let n = n.to_string_lossy();
            if n.strip_prefix("native-")
                .and_then(|v| v.strip_suffix(".db"))
                .is_some_and(|s| s.len() == 17 && s.bytes().all(|c| c.is_ascii_digit()))
            {
                files.push(f.path());
            }
        }
        files.sort();
        files.reverse();
        Ok(files)
    }
    // Restore only the simulated book. Never roll back the order intent journal.
    pub fn preview(&self, file: &Path) -> Result<Book> {
        ensure!(self.snapshots()?.iter().any(|p| p == file), "备份已失效");
        let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
        let check: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        ensure!(check == "ok", "备份校验失败");
        let text: String =
            db.query_row("SELECT value FROM kv WHERE key='book'", [], |r| r.get(0))?;
        let book: Book = serde_json::from_str(&text)?;
        Self::check_book(&book)?;
        Ok(book)
    }
    pub fn restore(&mut self, file: &Path) -> Result<Book> {
        let book = self.preview(file)?;
        self.snapshot(true)?;
        self.set("book", &book)?;
        Ok(book)
    }
}

#[cfg(test)]
mod remote_tests {
    use super::*;
    use rust_decimal::Decimal as D;
    #[test]
    fn daily_amount_and_request_id_survive_restart_and_restore() {
        let dir = std::env::temp_dir().join(format!(
            "rc-store-{}",
            crate::remote::link::token().unwrap()
        ));
        let mut a = Store::open(&dir).unwrap();
        a.snapshot(true).unwrap();
        let path = a.snapshots().unwrap().remove(0);
        a.remote_once("mobile", "once").unwrap();
        a.remote_budget("a", D::new(101, 2), D::from(2), true)
            .unwrap();
        a.restore(&path).unwrap();
        drop(a);
        let mut b = Store::open(&dir).unwrap();
        assert!(b.remote_once("mobile", "once").is_err());
        assert!(b.remote_budget("b", D::ONE, D::from(2), true).is_err());
        b.remote_budget("c", D::new(99, 2), D::from(2), true)
            .unwrap();
        assert!(b
            .remote_budget("d", D::new(1, 10), D::from(2), false)
            .is_err());
        drop(b);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
