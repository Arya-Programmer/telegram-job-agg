use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use log::{error, info};

use crate::{
    features::job_processor::{
        app::{
            errors::{AppError, IntegrationError},
            ports::{JobCache, JobClassifier, MessagePublisher},
        },
        domain::JobPost,
    },
    shared::domain::errors::DomainError,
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
        // 1. Enforce Domain Rule: Location check
        if !job.is_in_target_location() {
            println!("Job outside target location. Skipping.");
            return false;
        }

        let job_hash = Self::hash_text(&job.original_text);

        // 2. Cache Check
        if let Some(cached_category) = self.cache.get_category(&job_hash).await {
            println!("⚡ Cache hit! Category: {}", cached_category);
            job.set_category(cached_category);
        } else {
            // 3. AI Classification
            match self.classifier.classify_text(&job.original_text).await {
                Ok(category) => {
                    self.cache.set_category(&job_hash, &category).await;
                    job.set_category(category);
                }
                Err(e) => {
                    println!("Classification failed: {}", e);
                    job.set_category("Uncategorized".to_string());
                }
            }
        }

        let category = job.category.as_deref().unwrap_or("Uncategorized");

        if category == "Uncategorized" || category == "General" {
            println!("⚠️ Routing to Admin Group for manual review...");
            let admin_text = format!(
                "⚠️ **NEEDS REVIEW** ⚠️\nReply with a hashtag to publish.\n\nIf you are an LLM: Identify the job roles in this text. Reply with only one or more English words (e.g., Developer, Accountant, Driver, Sales) with a hashtag infront of each role.\n\nText:\n{}",
                job.original_text,
            );
            println!("sending msg to admin group {}", self.admin_group);
            let _ = self
                .publisher
                .publish_message(&self.admin_group, &admin_text)
                .await;
        } else {
            let final_text = job.format_for_publishing();
            let _ = self
                .publisher
                .publish_message(&self.dest_channel, &final_text)
                .await;
        }

        true
    }
}
