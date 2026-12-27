use super::PortError;
use crate::features::job_processor::domain::JobAnalysis;

#[async_trait::async_trait]
pub trait JobClassifier: Send + Sync {
    /// `Err` means the AI could not be reached or answered nonsense, never "unclear".
    async fn classify(&self, text: &str) -> Result<JobAnalysis, PortError>;
}
