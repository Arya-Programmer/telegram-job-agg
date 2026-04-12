#[async_trait::async_trait]
pub trait JobCache: Send + Sync {
    async fn get_category(&self, job_hash: &str) -> Option<String>;
    async fn set_category(&self, job_hash: &str, category: &str);
}
