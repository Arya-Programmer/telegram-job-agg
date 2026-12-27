use chrono::{DateTime, Utc};

use super::PortError;
use crate::features::job_processor::domain::{JobAnalysis, JobRecord, JobStatus, NewJobRecord};

/// Every job the bot has handled. Survives restarts.
#[async_trait::async_trait]
pub trait JobStore: Send + Sync {
    async fn insert(&self, record: NewJobRecord) -> Result<JobRecord, PortError>;
    /// Writes every field of `record` over the row with the same id.
    async fn update(&self, record: &JobRecord) -> Result<(), PortError>;
    /// Newest first. `status: None` means any status.
    async fn since(
        &self,
        since: DateTime<Utc>,
        status: Option<JobStatus>,
    ) -> Result<Vec<JobRecord>, PortError>;
    async fn by_review_message(&self, message_id: i32) -> Result<Option<JobRecord>, PortError>;
}

/// AI answers by text, so the same text is never paid for twice.
#[async_trait::async_trait]
pub trait AnalysisCache: Send + Sync {
    async fn get_analysis(&self, text: &str) -> Result<Option<JobAnalysis>, PortError>;
    async fn put_analysis(&self, text: &str, analysis: &JobAnalysis) -> Result<(), PortError>;
}

/// Small values that must survive restarts, such as a refreshed access token.
#[async_trait::async_trait]
pub trait SettingsStore: Send + Sync {
    async fn get_setting(&self, key: &str) -> Result<Option<String>, PortError>;
    async fn set_setting(&self, key: &str, value: &str) -> Result<(), PortError>;
}
