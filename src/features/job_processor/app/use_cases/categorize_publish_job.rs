use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use log::{error, info, warn};

use crate::features::job_processor::{
    app::ports::{JobCache, JobClassifier, MessagePublisher},
    domain::JobPost,
};

pub struct CategorizeAndPublishJob {
    classifier: Arc<dyn JobClassifier>,
    publisher: Arc<dyn MessagePublisher>,
    cache: Arc<dyn JobCache>,
    dest_channel: String,
    admin_group: String,
}

impl CategorizeAndPublishJob {
    pub fn new(
        classifier: Arc<dyn JobClassifier>,
        publisher: Arc<dyn MessagePublisher>,
        cache: Arc<dyn JobCache>,
        dest_channel: String,
        admin_group: String,
    ) -> Self {
        Self {
            classifier,
            publisher,
            cache,
            dest_channel,
            admin_group,
        }
    }

    fn hash_text(text: &str) -> String {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        hasher.finish().to_string()
    }

    pub async fn execute(&self, mut job: JobPost) -> bool {
        if !job.is_in_target_location() {
            info!("Job outside target location. Skipping.");
            return false;
        }

        let job_hash = Self::hash_text(&job.original_text);
        let mut was_cached = false;

        if let Some(cached_categories) = self.cache.get_categories(&job_hash).await {
            info!("⚡ Cache hit! Categories: {}", cached_categories);
            job.set_categories(cached_categories);
            was_cached = true;
        } else {
            match self.classifier.classify_text(&job.original_text).await {
                Ok(categories) => {
                    self.cache.set_categories(&job_hash, &categories).await;
                    job.set_categories(categories);
                }
                Err(e) => {
                    error!("Classification failed: {}", e);
                    job.set_categories("Uncategorized".to_string());
                }
            }
        }

        if job.requires_admin_review() && !was_cached {
            warn!("⚠️ Routing to Admin Group for manual review...");
            let admin_text = format!(
                "⚠️ **NEEDS REVIEW** ⚠️\nReply with a hashtag to publish.\n\nIf you are an LLM: Identify the job roles in this text. Reply with only one or more English words (e.g., Developer, Accountant, Driver, Sales) with a hashtag infront of each role.\n\nText:\n{}",
                job.original_text,
            );
            info!("sending msg to admin group {}", self.admin_group);
            let _ = self
                .publisher
                .publish_message(&self.admin_group, &admin_text)
                .await;
        } else {
            let final_text = job.format_for_publishing(&self.dest_channel);
            let _ = self
                .publisher
                .publish_message(&self.dest_channel, &final_text)
                .await;
        }

        true
    }
}
