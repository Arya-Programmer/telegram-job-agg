use std::error::Error;

#[async_trait::async_trait]
pub trait JobClassifier: Send + Sync {
    async fn classify_text(&self, text: &str) -> Result<String, Box<dyn Error + Send + Sync>>;
}
