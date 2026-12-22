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
            CREATE TABLE IF NOT EXISTS intent (id TEXT PRIMARY KEY, instrument TEXT, result TEXT, created INTEGER);")?;
        let s = Self {
            db,
            root: dir.into(),
            backup_note: String::new(),
        };
        if let Some(b) = s.get::<Book>("book")? {
            ensure!(
                b.positions
                    .iter()
                    .all(|p| p.order.qty > rust_decimal::Decimal::ZERO)
                    && b.pending.iter().all(|o| o.limit.is_some()),
                "账本校验失败，请恢复备份"
            );
        } else {
            s.set("book", &Book::default())?;
        }
        Ok(s)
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
    pub fn reserve(&self, id: &str, market: &str) -> Result<()> {
        let unknown: i64 = self.db.query_row(
            "SELECT count(*) FROM intent WHERE instrument=?1 AND result='pending'",
            [market],
            |r| r.get(0),
        )?;
        ensure!(unknown == 0, "上一笔回报未确认，请先同步订单");
        self.db.execute(
            "INSERT INTO intent VALUES(?1,?2,'pending',?3)",
            params![id, market, now()],
        )?;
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
        let mut files = Vec::new();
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
        for old in files.iter().rev().skip(28) {
            fs::remove_file(old)?;
        }
        Ok(())
    }
}
