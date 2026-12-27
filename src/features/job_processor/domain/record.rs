use chrono::{DateTime, Utc};

use super::JobAnalysis;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    /// Saved before sending, so a crash in the middle never posts twice.
    Publishing,
    PendingReview,
    Published,
    /// An admin threw it away, or it was not a job.
    Rejected,
    /// Sending failed. Does not count as a duplicate, so it can be tried again.
    Failed,
}

#[derive(Debug, Clone)]
pub struct NewJobRecord {
    /// Cleaned text, exactly as it will be published (without hashtags).
    pub text: String,
    pub source: String,
    pub status: JobStatus,
    pub analysis: JobAnalysis,
}

#[derive(Debug, Clone)]
pub struct JobRecord {
    pub id: i64,
    pub text: String,
    pub source: String,
    pub status: JobStatus,
    pub analysis: JobAnalysis,
    /// Id of the "needs review" message in the admin group.
    pub review_message_id: Option<i32>,
    /// Id of the post in our channel.
    pub channel_message_id: Option<i32>,
    pub created_at: DateTime<Utc>,
}
