use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Serialize)]
pub struct HealthReport {
    pub status: String,
    pub timestamp: DateTime<Utc>,
    pub version: String,
}

impl HealthReport {
    pub fn new(status: &str, version: &str) -> Self {
        Self {
            status: status.to_string(),
            timestamp: Utc::now(),
            version: version.to_string(),
        }
    }
}
