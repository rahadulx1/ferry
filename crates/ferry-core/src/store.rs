use crate::category::{Category, DEFAULTS};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Downloading,
    Paused,
    Completed,
    Failed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Downloading => "downloading",
            Status::Paused => "paused",
            Status::Completed => "completed",
            Status::Failed => "failed",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "downloading" => Status::Downloading,
            "paused" => Status::Paused,
            "completed" => Status::Completed,
            "failed" => Status::Failed,
            _ => Status::Queued,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadRow {
    pub id: i64,
    pub url: String,
    pub referrer: Option<String>,
    pub file_name: String,
    pub save_path: String,
    pub size: Option<u64>,
    pub downloaded: u64,
    pub status: Status,
    pub error: Option<String>,
    pub category_id: Option<i64>,
    pub queue_id: i64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queue {
    pub id: i64,
    pub name: String,
    pub max_parallel: u32,
    /// Schedule as JSON (start/stop times, days); enforced by the app layer.
    pub schedule: Option<String>,
    /// `none`, `exit`, `sleep`, `shutdown` or `command:<cmd>`; executed by the app layer.
    pub after_finish: String,
}

/// Request headers saved so a download can resume with the same cookies / UA.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedHeaders {
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub extra: Vec<(String, String)>,
}

/// Options chosen per download (`checksum` is `algo:hex`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunOpts {
    pub connections: Option<u32>,
    pub speed_limit: Option<u64>,
    pub checksum: Option<String>,
}

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS downloads (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  url TEXT NOT NULL, referrer TEXT, file_name TEXT NOT NULL, save_path TEXT NOT NULL,
  size INTEGER, downloaded INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL, error TEXT,
  category_id INTEGER, queue_id INTEGER NOT NULL, etag TEXT, last_modified TEXT,
  created_at INTEGER NOT NULL, finished_at INTEGER,
  connections INTEGER, speed_limit INTEGER, checksum TEXT
);
CREATE TABLE IF NOT EXISTS categories (
  id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, extensions TEXT NOT NULL, folder TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS queues (
  id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, max_parallel INTEGER NOT NULL,
  schedule TEXT, after_finish TEXT NOT NULL DEFAULT 'none'
);
CREATE TABLE IF NOT EXISTS site_logins (
  host_pattern TEXT PRIMARY KEY, username TEXT NOT NULL  -- password lives in the OS keychain
);
CREATE TABLE IF NOT EXISTS headers (
  download_id INTEGER PRIMARY KEY, cookies TEXT, user_agent TEXT, extra TEXT
);
";

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn row_to_download(r: &sqlx::sqlite::SqliteRow) -> DownloadRow {
    DownloadRow {
        id: r.get("id"),
        url: r.get("url"),
        referrer: r.get("referrer"),
        file_name: r.get("file_name"),
        save_path: r.get("save_path"),
        size: r.get::<Option<i64>, _>("size").map(|v| v as u64),
        downloaded: r.get::<i64, _>("downloaded") as u64,
        status: Status::parse(&r.get::<String, _>("status")),
        error: r.get("error"),
        category_id: r.get("category_id"),
        queue_id: r.get("queue_id"),
        etag: r.get("etag"),
        last_modified: r.get("last_modified"),
        created_at: r.get("created_at"),
        finished_at: r.get("finished_at"),
    }
}

impl Store {
    pub async fn open(path: &Path) -> Result<Self> {
        let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
            .create_if_missing(true);
        Self::connect(opts, 4).await
    }

    pub async fn open_memory() -> Result<Self> {
        // one connection: each in-memory connection would otherwise be its own database
        Self::connect(SqliteConnectOptions::from_str("sqlite::memory:")?, 1).await
    }

    async fn connect(opts: SqliteConnectOptions, n: u32) -> Result<Self> {
        let pool = SqlitePoolOptions::new().max_connections(n).connect_with(opts).await?;
        for stmt in SCHEMA.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            sqlx::query(stmt).execute(&pool).await?;
        }
        // databases created before external downloads existed lack these columns
        let cols: Vec<String> =
            sqlx::query("PRAGMA table_info(downloads)").fetch_all(&pool).await?.iter().map(|r| r.get("name")).collect();
        if !cols.iter().any(|c| c == "kind") {
            sqlx::query("ALTER TABLE downloads ADD COLUMN kind TEXT NOT NULL DEFAULT 'http'").execute(&pool).await?;
            sqlx::query("ALTER TABLE downloads ADD COLUMN kind_opts TEXT").execute(&pool).await?;
        }
        Ok(Self { pool })
    }

    /// Insert default categories (folders under `base`) and a "Main" queue if absent.
    pub async fn seed(&self, base: &Path, max_parallel: u32) -> Result<()> {
        for (name, exts) in DEFAULTS {
            sqlx::query("INSERT OR IGNORE INTO categories (name, extensions, folder) VALUES (?, ?, ?)")
                .bind(name)
                .bind(exts)
                .bind(base.join(name).to_string_lossy().into_owned())
                .execute(&self.pool)
                .await?;
        }
        sqlx::query("INSERT OR IGNORE INTO queues (id, name, max_parallel) VALUES (1, 'Main', ?)")
            .bind(max_parallel as i64)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn categories(&self) -> Result<Vec<Category>> {
        let rows = sqlx::query("SELECT id, name, extensions, folder FROM categories ORDER BY id")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .iter()
            .map(|r| Category {
                id: r.get("id"),
                name: r.get("name"),
                extensions: r.get("extensions"),
                folder: r.get("folder"),
            })
            .collect())
    }

    pub async fn queues(&self) -> Result<Vec<Queue>> {
        let rows = sqlx::query("SELECT id, name, max_parallel, schedule, after_finish FROM queues ORDER BY id")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .iter()
            .map(|r| Queue {
                id: r.get("id"),
                name: r.get("name"),
                max_parallel: r.get::<i64, _>("max_parallel") as u32,
                schedule: r.get("schedule"),
                after_finish: r.get("after_finish"),
            })
            .collect())
    }

    pub async fn create_queue(&self, name: &str, max_parallel: u32) -> Result<i64> {
        let r = sqlx::query("INSERT INTO queues (name, max_parallel) VALUES (?, ?)")
            .bind(name)
            .bind(max_parallel as i64)
            .execute(&self.pool)
            .await?;
        Ok(r.last_insert_rowid())
    }

    pub async fn update_queue(&self, q: &Queue) -> Result<()> {
        sqlx::query("UPDATE queues SET name=?, max_parallel=?, schedule=?, after_finish=? WHERE id=?")
            .bind(&q.name)
            .bind(q.max_parallel as i64)
            .bind(&q.schedule)
            .bind(&q.after_finish)
            .bind(q.id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn add_download(
        &self,
        url: &str,
        referrer: Option<&str>,
        file_name: &str,
        save_path: &str,
        size: Option<u64>,
        category_id: Option<i64>,
        queue_id: i64,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<i64> {
        let r = sqlx::query(
            "INSERT INTO downloads (url, referrer, file_name, save_path, size, status, category_id, queue_id, etag, last_modified, created_at)
             VALUES (?, ?, ?, ?, ?, 'paused', ?, ?, ?, ?, ?)",
        )
        .bind(url)
        .bind(referrer)
        .bind(file_name)
        .bind(save_path)
        .bind(size.map(|s| s as i64))
        .bind(category_id)
        .bind(queue_id)
        .bind(etag)
        .bind(last_modified)
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(r.last_insert_rowid())
    }

    pub async fn get(&self, id: i64) -> Result<DownloadRow> {
        sqlx::query("SELECT * FROM downloads WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .map(|r| row_to_download(&r))
            .ok_or(Error::NotFound(id))
    }

    pub async fn list(&self) -> Result<Vec<DownloadRow>> {
        let rows = sqlx::query("SELECT * FROM downloads ORDER BY id").fetch_all(&self.pool).await?;
        Ok(rows.iter().map(row_to_download).collect())
    }

    pub async fn set_status(&self, id: i64, status: Status, error: Option<&str>) -> Result<()> {
        let finished = (status == Status::Completed).then(now);
        sqlx::query("UPDATE downloads SET status=?, error=?, finished_at=COALESCE(?, finished_at) WHERE id=?")
            .bind(status.as_str())
            .bind(error)
            .bind(finished)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_progress(&self, id: i64, downloaded: u64, size: Option<u64>) -> Result<()> {
        sqlx::query("UPDATE downloads SET downloaded=?, size=COALESCE(?, size) WHERE id=?")
            .bind(downloaded as i64)
            .bind(size.map(|s| s as i64))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// How a download is run: `http` (the segment engine) or an external runner's name,
    /// plus that runner's saved options.
    pub async fn kind(&self, id: i64) -> Result<(String, Option<String>)> {
        let r = sqlx::query("SELECT kind, kind_opts FROM downloads WHERE id=?").bind(id).fetch_optional(&self.pool).await?;
        r.map(|r| (r.get("kind"), r.get("kind_opts"))).ok_or(Error::NotFound(id))
    }

    pub async fn set_kind(&self, id: i64, kind: &str, opts: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE downloads SET kind=?, kind_opts=? WHERE id=?").bind(kind).bind(opts).bind(id).execute(&self.pool).await?;
        Ok(())
    }

    /// Point a download at the file it really produced.
    pub async fn set_file(&self, id: i64, file_name: &str, save_path: &str) -> Result<()> {
        sqlx::query("UPDATE downloads SET file_name=?, save_path=? WHERE id=?")
            .bind(file_name)
            .bind(save_path)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Is this path already claimed by any download (paused ones have nothing on disk yet)?
    pub async fn path_taken(&self, save_path: &str) -> Result<bool> {
        Ok(sqlx::query("SELECT 1 FROM downloads WHERE save_path = ?")
            .bind(save_path)
            .fetch_optional(&self.pool)
            .await?
            .is_some())
    }

    /// Per-download options that must survive a restart (never the password).
    pub async fn set_run_opts(&self, id: i64, o: &RunOpts) -> Result<()> {
        sqlx::query("UPDATE downloads SET connections=?, speed_limit=?, checksum=? WHERE id=?")
            .bind(o.connections.map(|v| v as i64))
            .bind(o.speed_limit.map(|v| v as i64))
            .bind(&o.checksum)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn run_opts(&self, id: i64) -> Result<RunOpts> {
        let r = sqlx::query("SELECT connections, speed_limit, checksum FROM downloads WHERE id=?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(r.map(|r| RunOpts {
            connections: r.get::<Option<i64>, _>("connections").map(|v| v as u32),
            speed_limit: r.get::<Option<i64>, _>("speed_limit").map(|v| v as u64),
            checksum: r.get("checksum"),
        })
        .unwrap_or_default())
    }

    pub async fn set_url(&self, id: i64, url: &str) -> Result<()> {
        sqlx::query("UPDATE downloads SET url=? WHERE id=?").bind(url).bind(id).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn delete(&self, id: i64) -> Result<()> {
        sqlx::query("DELETE FROM downloads WHERE id=?").bind(id).execute(&self.pool).await?;
        sqlx::query("DELETE FROM headers WHERE download_id=?").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn set_headers(&self, id: i64, h: &SavedHeaders) -> Result<()> {
        sqlx::query("INSERT OR REPLACE INTO headers (download_id, cookies, user_agent, extra) VALUES (?, ?, ?, ?)")
            .bind(id)
            .bind(&h.cookies)
            .bind(&h.user_agent)
            .bind(serde_json::to_string(&h.extra)?)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn headers(&self, id: i64) -> Result<SavedHeaders> {
        let r = sqlx::query("SELECT cookies, user_agent, extra FROM headers WHERE download_id=?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match r {
            None => SavedHeaders::default(),
            Some(r) => SavedHeaders {
                cookies: r.get("cookies"),
                user_agent: r.get("user_agent"),
                extra: r
                    .get::<Option<String>, _>("extra")
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default(),
            },
        })
    }

    pub async fn set_site_login(&self, host_pattern: &str, username: &str) -> Result<()> {
        sqlx::query("INSERT OR REPLACE INTO site_logins (host_pattern, username) VALUES (?, ?)")
            .bind(host_pattern)
            .bind(username)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn site_login(&self, host: &str) -> Result<Option<(String, String)>> {
        let rows = sqlx::query("SELECT host_pattern, username FROM site_logins").fetch_all(&self.pool).await?;
        Ok(rows
            .iter()
            .map(|r| (r.get::<String, _>(0), r.get::<String, _>(1)))
            .find(|(p, _)| match p.strip_prefix("*.") {
                Some(suffix) => host == suffix || host.ends_with(&format!(".{suffix}")),
                None => p == host,
            }))
    }
}
