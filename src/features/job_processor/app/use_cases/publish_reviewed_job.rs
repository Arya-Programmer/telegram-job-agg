use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::Arc,
};

use log::{error, info};

use crate::{
    features::job_processor::{
        app::{
            errors::{AppError, IntegrationError},
            ports::{JobCache, MessagePublisher},
        },
        domain::JobPost,
    },
    shared::domain::errors::DomainError,
};

pub struct PublishReviewedJobUseCase {
    publisher: Arc<dyn MessagePublisher>,
    cache: Arc<dyn JobCache>,
    dest_channel: String,
    admin_group: String,
}

impl PublishReviewedJobUseCase {
    pub fn new(
        publisher: Arc<dyn MessagePublisher>,
        cache: Arc<dyn JobCache>,
        dest_channel: String,
        admin_group: String,
    ) -> Self {
        Self {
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

    pub async fn execute(
        &self,
        admin_msg_id: i32,
        admin_hashtag: &str,
        bot_msg_id: i32,
        original_bot_text: &str,
    ) -> Result<(), AppError> {
        let clean_original_text = original_bot_text
            .replace(
                "⚠️ **NEEDS REVIEW** ⚠️\nReply with a hashtag to publish.\n\nIf you are an LLM: Identify the job roles in this text. Reply with only one or more English words (e.g., Developer, Accountant, Driver, Sales) with a hashtag infront of each role.\n\nText:",
                "",
            )
            .trim()
            .to_string();

        let mut job = match JobPost::new(clean_original_text) {
            Ok(job) => job,
            Err(e) => return Err(DomainError::EmptyValue(e.to_string()).into()),
        };

        job.set_categories(admin_hashtag.to_string());

        let job_hash = Self::hash_text(&job.original_text);
        self.cache.set_categories(&job_hash, admin_hashtag).await;

        let final_text = job.format_for_publishing(&self.dest_channel);

        match self
            .publisher
            .publish_message(&self.dest_channel, &final_text)
            .await
        {
            Ok(_) => info!("Published to destination channel with admin specified tags"),
            Err(e) => {
                error!("Failed to publish to destination channel: {}", e);
                return Err(IntegrationError::PublishFailed(e.to_string()).into());
            }
        }

        self.publisher
            .react_to_message(&self.admin_group, admin_msg_id, "👍")
            .await
            .map_err(|e| {
                IntegrationError::PublishFailed(
                    format!("Reacting to message in admin group failed: {}", e).to_string(),
                )
            })?;

        self.publisher
            .delete_message(&self.admin_group, bot_msg_id)
            .await
            .map_err(|e| {
                IntegrationError::PublishFailed(
                    format!("Deleting message from admin group failed: {}", e).to_string(),
                )
            })?;

        Ok(())
    }
}
