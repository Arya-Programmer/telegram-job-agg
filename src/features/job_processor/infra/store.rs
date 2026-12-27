use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use libsql::{Connection, Row, TransactionBehavior, Value, params};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use super::gemini;
use crate::features::job_processor::app::ports::{
    AnalysisCache, JobStore, PortError, SettingsStore,
};
use crate::features::job_processor::domain::{JobAnalysis, JobRecord, JobStatus, NewJobRecord};

/// Each entry moves the database one version up. Only ever add to the end.
const MIGRATIONS: [&str; 1] = ["
    CREATE TABLE jobs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        text TEXT NOT NULL,
        source TEXT NOT NULL,
        status TEXT NOT NULL,
        analysis TEXT NOT NULL,
        review_message_id INTEGER,
        channel_message_id INTEGER,
        created_at INTEGER NOT NULL,
        interrupted INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX jobs_created_at ON jobs (created_at);
    CREATE INDEX jobs_review_message_id ON jobs (review_message_id);
    CREATE TABLE analyses (
        key TEXT PRIMARY KEY,
        prompt TEXT NOT NULL,
        analysis TEXT NOT NULL,
        created_at INTEGER NOT NULL
    );
    CREATE TABLE settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
"];

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const ANALYSES_IN_MEMORY: u64 = 1000;
const JOB_COLUMNS: &str =
    "id, text, source, status, analysis, review_message_id, channel_message_id, created_at";

pub struct SqliteStore {
    // One connection behind a lock: writes never collide, and the id of a new row
    // cannot be mixed up with another caller's.
    connection: Mutex<Connection>,
    /// Hash of the prompt that cached answers belong to.
    prompt: String,
    recent: moka::future::Cache<String, JobAnalysis>,
}

impl SqliteStore {
    pub async fn open(path: impl AsRef<Path>) -> Result<Self, PortError> {
        Self::open_for_prompt(path.as_ref(), &gemini::prompt_marker()).await
    }

    async fn open_for_prompt(path: &Path, prompt: &str) -> Result<Self, PortError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        create_private_file(path)?;

        let connection = libsql::Builder::new_local(path).build().await?.connect()?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        connection
            .execute_batch("PRAGMA journal_mode = WAL;")
            .await?;
        migrate(&connection).await?;

        let prompt = hash(&[prompt]);
        connection
            .execute(
                "DELETE FROM analyses WHERE prompt <> ?1",
                params![prompt.clone()],
            )
            .await?;

        Ok(Self {
            connection: Mutex::new(connection),
            prompt,
            recent: moka::future::Cache::new(ANALYSES_IN_MEMORY),
        })
    }

    /// Deletes jobs and cached answers older than this. Returns how many jobs went.
    /// Settings are kept.
    pub async fn prune(&self, older_than_days: u32) -> Result<u64, PortError> {
        let age = chrono::Duration::days(older_than_days.into());
        let Some(limit) = Utc::now().checked_sub_signed(age) else {
            return Ok(0);
        };
        let limit = limit.timestamp_millis();

        let connection = self.connection.lock().await;
        connection
            .execute("DELETE FROM analyses WHERE created_at < ?1", params![limit])
            .await?;
        Ok(connection
            .execute("DELETE FROM jobs WHERE created_at < ?1", params![limit])
            .await?)
    }

    /// Counts jobs that a crash left half sent. Call once at startup, before sending
    /// anything. The rows stay `Publishing`: nobody knows if the post went out, so they
    /// must keep counting as handled. Each one is reported only once.
    pub async fn recover_interrupted(&self) -> Result<u64, PortError> {
        Ok(self
            .connection
            .lock()
            .await
            .execute(
                "UPDATE jobs SET interrupted = 1 WHERE status = ?1 AND interrupted = 0",
                params![status_text(JobStatus::Publishing)],
            )
            .await?)
    }

    fn analysis_key(&self, text: &str) -> String {
        hash(&[&self.prompt, text])
    }
}

#[async_trait::async_trait]
impl JobStore for SqliteStore {
    async fn insert(&self, record: NewJobRecord) -> Result<JobRecord, PortError> {
        let created_at = Utc::now().timestamp_millis();
        let analysis = serde_json::to_string(&record.analysis)?;

        let connection = self.connection.lock().await;
        connection
            .execute(
                "INSERT INTO jobs (text, source, status, analysis, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    record.text.clone(),
                    record.source.clone(),
                    status_text(record.status),
                    analysis,
                    created_at
                ],
            )
            .await?;

        Ok(JobRecord {
            id: connection.last_insert_rowid(),
            text: record.text,
            source: record.source,
            status: record.status,
            analysis: record.analysis,
            review_message_id: None,
            channel_message_id: None,
            created_at: time_from_millis(created_at)?,
        })
    }

    async fn update(&self, record: &JobRecord) -> Result<(), PortError> {
        let changed = self
            .connection
            .lock()
            .await
            .execute(
                "UPDATE jobs SET text = ?2, source = ?3, status = ?4, analysis = ?5,
                 review_message_id = ?6, channel_message_id = ?7, created_at = ?8
                 WHERE id = ?1",
                params![
                    record.id,
                    record.text.clone(),
                    record.source.clone(),
                    status_text(record.status),
                    serde_json::to_string(&record.analysis)?,
                    record.review_message_id,
                    record.channel_message_id,
                    record.created_at.timestamp_millis()
                ],
            )
            .await?;
        if changed == 0 {
            return Err(format!("job {} is not in the database", record.id).into());
        }
        Ok(())
    }

    async fn since(
        &self,
        since: DateTime<Utc>,
        status: Option<JobStatus>,
    ) -> Result<Vec<JobRecord>, PortError> {
        let status = status.map_or(Value::Null, |s| status_text(s).into());
        let connection = self.connection.lock().await;
        let mut rows = connection
            .query(
                &format!(
                    "SELECT {JOB_COLUMNS} FROM jobs
                     WHERE created_at >= ?1 AND (?2 IS NULL OR status = ?2)
                     ORDER BY created_at DESC, id DESC"
                ),
                params![since.timestamp_millis(), status],
            )
            .await?;

        let mut jobs = Vec::new();
        while let Some(row) = rows.next().await? {
            jobs.push(job_from_row(&row)?);
        }
        Ok(jobs)
    }

    async fn by_review_message(&self, message_id: i32) -> Result<Option<JobRecord>, PortError> {
        let connection = self.connection.lock().await;
        let mut rows = connection
            .query(
                &format!(
                    "SELECT {JOB_COLUMNS} FROM jobs WHERE review_message_id = ?1
                     ORDER BY id DESC LIMIT 1"
                ),
                params![message_id],
            )
            .await?;
        rows.next().await?.map(|row| job_from_row(&row)).transpose()
    }
}

#[async_trait::async_trait]
impl AnalysisCache for SqliteStore {
    async fn get_analysis(&self, text: &str) -> Result<Option<JobAnalysis>, PortError> {
        let key = self.analysis_key(text);
        if let Some(analysis) = self.recent.get(&key).await {
            return Ok(Some(analysis));
        }

        let json: Option<String> = {
            let connection = self.connection.lock().await;
            let mut rows = connection
                .query(
                    "SELECT analysis FROM analyses WHERE key = ?1",
                    params![key.clone()],
                )
                .await?;
            rows.next().await?.map(|row| row.get(0)).transpose()?
        };

        // An entry that cannot be read is simply asked for again.
        let analysis: Option<JobAnalysis> = json.and_then(|j| serde_json::from_str(&j).ok());
        if let Some(analysis) = &analysis {
            self.recent.insert(key, analysis.clone()).await;
        }
        Ok(analysis)
    }

    async fn put_analysis(&self, text: &str, analysis: &JobAnalysis) -> Result<(), PortError> {
        let key = self.analysis_key(text);
        self.connection
            .lock()
            .await
            .execute(
                "INSERT OR REPLACE INTO analyses (key, prompt, analysis, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    key.clone(),
                    self.prompt.clone(),
                    serde_json::to_string(analysis)?,
                    Utc::now().timestamp_millis()
                ],
            )
            .await?;
        self.recent.insert(key, analysis.clone()).await;
        Ok(())
    }
}

#[async_trait::async_trait]
impl SettingsStore for SqliteStore {
    async fn get_setting(&self, key: &str) -> Result<Option<String>, PortError> {
        let connection = self.connection.lock().await;
        let mut rows = connection
            .query("SELECT value FROM settings WHERE key = ?1", params![key])
            .await?;
        Ok(rows.next().await?.map(|row| row.get(0)).transpose()?)
    }

    async fn set_setting(&self, key: &str, value: &str) -> Result<(), PortError> {
        self.connection
            .lock()
            .await
            .execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                params![key, value],
            )
            .await?;
        Ok(())
    }
}

/// The settings can hold access tokens, so only the owner may read the file.
fn create_private_file(path: &Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options.open(path) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

async fn migrate(connection: &Connection) -> Result<(), PortError> {
    // Immediate, so two processes starting together cannot both migrate.
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .await?;
    let version: u64 = {
        let mut rows = transaction.query("PRAGMA user_version", ()).await?;
        let row = rows.next().await?.ok_or("no user_version")?;
        row.get(0)?
    };
    let version = usize::try_from(version)?;
    if version > MIGRATIONS.len() {
        return Err(format!("the database is from a newer bot (version {version})").into());
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        transaction.execute_batch(sql).await?;
        transaction
            .execute_batch(&format!("PRAGMA user_version = {};", index + 1))
            .await?;
    }
    transaction.commit().await?;
    Ok(())
}

fn hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn status_text(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Publishing => "publishing",
        JobStatus::PendingReview => "pending_review",
        JobStatus::Published => "published",
        JobStatus::Rejected => "rejected",
        JobStatus::Failed => "failed",
    }
}

fn status_from_text(text: &str) -> Result<JobStatus, PortError> {
    Ok(match text {
        "publishing" => JobStatus::Publishing,
        "pending_review" => JobStatus::PendingReview,
        "published" => JobStatus::Published,
        "rejected" => JobStatus::Rejected,
        "failed" => JobStatus::Failed,
        other => return Err(format!("unknown job status in the database: {other}").into()),
    })
}

fn time_from_millis(millis: i64) -> Result<DateTime<Utc>, PortError> {
    DateTime::from_timestamp_millis(millis).ok_or_else(|| "bad date in the database".into())
}

fn job_from_row(row: &Row) -> Result<JobRecord, PortError> {
    Ok(JobRecord {
        id: row.get(0)?,
        text: row.get(1)?,
        source: row.get(2)?,
        status: status_from_text(row.get_str(3)?)?,
        analysis: analysis_from_json(row.get_str(4)?)?,
        review_message_id: row.get(5)?,
        channel_message_id: row.get(6)?,
        created_at: time_from_millis(row.get(7)?)?,
    })
}

/// Skips categories that no longer exist, so shortening the list never makes old jobs
/// unreadable.
fn analysis_from_json(json: &str) -> Result<JobAnalysis, PortError> {
    let mut value: serde_json::Value = serde_json::from_str(json)?;
    if let Some(categories) = value["categories"].as_array_mut() {
        categories.retain(|c| {
            serde_json::from_value::<crate::features::job_processor::domain::Category>(c.clone())
                .is_ok()
        });
    }
    Ok(serde_json::from_value(value)?)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::features::job_processor::domain::Category;

    fn analysis() -> JobAnalysis {
        JobAnalysis {
            is_job: true,
            categories: vec![Category::IT, Category::NGO],
            title_ku: Some("گەشەپێدەر".into()),
            company: None,
            city_ku: Some("هەولێر".into()),
            salary: None,
        }
    }

    fn job(text: &str, status: JobStatus) -> NewJobRecord {
        NewJobRecord {
            text: text.into(),
            source: "channel".into(),
            status,
            analysis: analysis(),
        }
    }

    fn long_ago() -> DateTime<Utc> {
        DateTime::UNIX_EPOCH
    }

    async fn run_sql(store: &SqliteStore, sql: &str) {
        let connection = store.connection.lock().await;
        connection.execute_batch(sql).await.unwrap();
    }

    #[tokio::test]
    async fn everything_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/folder/bot.db");

        let store = SqliteStore::open(&path).await.unwrap();
        let mut record = store
            .insert(job("کار ١", JobStatus::PendingReview))
            .await
            .unwrap();
        assert_eq!(record.review_message_id, None);
        record.review_message_id = Some(77);
        record.channel_message_id = Some(5);
        record.status = JobStatus::Published;
        record.text = "کار ٢".into();
        store.update(&record).await.unwrap();
        store.put_analysis("text", &analysis()).await.unwrap();
        store.set_setting("token", "a").await.unwrap();
        store.set_setting("token", "b").await.unwrap();
        drop(store);

        let store = SqliteStore::open(&path).await.unwrap();
        let found = store.by_review_message(77).await.unwrap().unwrap();
        assert_eq!(found.id, record.id);
        assert_eq!(found.text, "کار ٢");
        assert_eq!(found.source, "channel");
        assert_eq!(found.status, JobStatus::Published);
        assert_eq!(found.analysis, analysis());
        assert_eq!(found.channel_message_id, Some(5));
        assert_eq!(found.created_at, record.created_at);
        assert!(store.by_review_message(78).await.unwrap().is_none());
        assert_eq!(store.get_analysis("text").await.unwrap(), Some(analysis()));
        assert_eq!(store.get_analysis("other").await.unwrap(), None);
        assert_eq!(
            store.get_setting("token").await.unwrap().as_deref(),
            Some("b")
        );
        assert_eq!(store.get_setting("missing").await.unwrap(), None);
    }

    #[tokio::test]
    async fn uses_wal_and_records_its_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bot.db");
        let store = SqliteStore::open(&path).await.unwrap();
        {
            let connection = store.connection.lock().await;
            let mut rows = connection.query("PRAGMA journal_mode", ()).await.unwrap();
            let mode: String = rows.next().await.unwrap().unwrap().get(0).unwrap();
            assert_eq!(mode, "wal");
            let mut rows = connection.query("PRAGMA user_version", ()).await.unwrap();
            let version: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
            assert_eq!(version, MIGRATIONS.len() as i64);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        run_sql(&store, "PRAGMA user_version = 99;").await;
        drop(store);
        assert!(SqliteStore::open(&path).await.is_err());
    }

    #[tokio::test]
    async fn since_filters_and_puts_the_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteStore::open(dir.path().join("bot.db")).await.unwrap();
        let mut old = store
            .insert(job("old", JobStatus::Published))
            .await
            .unwrap();
        old.created_at -= chrono::Duration::days(10);
        store.update(&old).await.unwrap();
        store.insert(job("a", JobStatus::Published)).await.unwrap();
        store.insert(job("b", JobStatus::Failed)).await.unwrap();

        let texts = |jobs: Vec<JobRecord>| jobs.into_iter().map(|j| j.text).collect::<Vec<_>>();
        let week_ago = Utc::now() - chrono::Duration::days(7);
        assert_eq!(
            texts(store.since(week_ago, None).await.unwrap()),
            ["b", "a"]
        );
        assert_eq!(
            texts(
                store
                    .since(long_ago(), Some(JobStatus::Published))
                    .await
                    .unwrap()
            ),
            ["a", "old"]
        );
    }

    #[tokio::test]
    async fn updating_a_missing_job_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteStore::open(dir.path().join("bot.db")).await.unwrap();
        let mut record = store.insert(job("a", JobStatus::Published)).await.unwrap();
        record.id += 1;
        assert!(store.update(&record).await.is_err());
    }

    #[tokio::test]
    async fn a_new_prompt_forgets_old_answers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bot.db");
        let store = SqliteStore::open_for_prompt(&path, "one").await.unwrap();
        store.put_analysis("text", &analysis()).await.unwrap();
        drop(store);

        let store = SqliteStore::open_for_prompt(&path, "two").await.unwrap();
        assert_eq!(store.get_analysis("text").await.unwrap(), None);
    }

    #[tokio::test]
    async fn prune_removes_only_what_is_old() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bot.db");
        let store = SqliteStore::open(&path).await.unwrap();
        let mut old = store
            .insert(job("old", JobStatus::Published))
            .await
            .unwrap();
        old.created_at -= chrono::Duration::days(100);
        store.update(&old).await.unwrap();
        store
            .insert(job("new", JobStatus::Published))
            .await
            .unwrap();
        store.put_analysis("old", &analysis()).await.unwrap();
        run_sql(&store, "UPDATE analyses SET created_at = 0;").await;
        store.put_analysis("new", &analysis()).await.unwrap();
        store.set_setting("token", "a").await.unwrap();

        assert_eq!(store.prune(u32::MAX).await.unwrap(), 0);
        assert_eq!(store.prune(90).await.unwrap(), 1);
        assert_eq!(store.since(long_ago(), None).await.unwrap().len(), 1);
        drop(store);

        let store = SqliteStore::open(&path).await.unwrap();
        assert_eq!(store.get_analysis("old").await.unwrap(), None);
        assert!(store.get_analysis("new").await.unwrap().is_some());
        assert!(store.get_setting("token").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn interrupted_jobs_are_reported_once_and_stay_handled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bot.db");
        let store = SqliteStore::open(&path).await.unwrap();
        store.insert(job("a", JobStatus::Publishing)).await.unwrap();
        store.insert(job("b", JobStatus::Published)).await.unwrap();
        drop(store);

        let store = SqliteStore::open(&path).await.unwrap();
        assert_eq!(store.recover_interrupted().await.unwrap(), 1);
        assert_eq!(store.recover_interrupted().await.unwrap(), 0);
        let left = store
            .since(long_ago(), Some(JobStatus::Publishing))
            .await
            .unwrap();
        assert_eq!(left.len(), 1);
    }

    #[tokio::test]
    async fn a_category_that_no_longer_exists_does_not_break_old_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteStore::open(dir.path().join("bot.db")).await.unwrap();
        store.insert(job("a", JobStatus::Published)).await.unwrap();
        run_sql(
            &store,
            "UPDATE jobs SET analysis = replace(analysis, 'NGO', 'Gone');",
        )
        .await;
        let jobs = store.since(long_ago(), None).await.unwrap();
        assert_eq!(jobs[0].analysis.categories, [Category::IT]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn many_callers_and_a_second_connection_do_not_clash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bot.db");
        let (one, two) = tokio::join!(SqliteStore::open(&path), SqliteStore::open(&path));
        let stores = [Arc::new(one.unwrap()), Arc::new(two.unwrap())];

        let mut tasks = tokio::task::JoinSet::new();
        for i in 0..100 {
            let store = stores[i % 2].clone();
            tasks.spawn(async move {
                let text = format!("job {i}");
                let mut record = store
                    .insert(job(&text, JobStatus::Publishing))
                    .await
                    .unwrap();
                record.review_message_id = Some(i as i32);
                record.status = JobStatus::PendingReview;
                store.update(&record).await.unwrap();
                store.put_analysis("same", &analysis()).await.unwrap();
                let found = store.by_review_message(i as i32).await.unwrap().unwrap();
                assert_eq!(found.text, text);
            });
        }
        while let Some(result) = tasks.join_next().await {
            result.unwrap();
        }
        assert_eq!(stores[0].since(long_ago(), None).await.unwrap().len(), 100);
    }
}
