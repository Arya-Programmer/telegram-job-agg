use moka::future::Cache;
use std::time::Duration;

use crate::features::job_processor::app::ports::JobCache;

pub struct MokaJobCache {
    cache: Cache<String, String>,
}

impl MokaJobCache {
    pub fn new() -> Self {
        let ttl = Duration::from_secs(3 * 24 * 60 * 60);

        let cache = Cache::builder()
            .time_to_live(ttl)
            .max_capacity(10_000)
            .build();

        Self { cache }
    }
}

#[async_trait::async_trait]
impl JobCache for MokaJobCache {
    async fn get_categories(&self, job_hash: &str) -> Option<String> {
        self.cache.get(job_hash).await
    }

    async fn set_categories(&self, job_hash: &str, category: &str) {
        self.cache
            .insert(job_hash.to_string(), category.to_string())
            .await;
    }
}
