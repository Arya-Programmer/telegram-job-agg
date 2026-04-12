use std::error::Error;

#[async_trait::async_trait]
pub trait MessagePublisher: Send + Sync {
    async fn publish_message(
        &self,
        destination: &str,
        text: &str,
    ) -> Result<(), Box<dyn Error + Send + Sync>>;

    async fn react_to_message(
        &self,
        destination: &str,
        reply_to_msg_id: i32,
        emoticon: &str,
    ) -> Result<(), Box<dyn Error + Send + Sync>>;

    async fn delete_message(
        &self,
        destination: &str,
        admin_msg_id: i32,
    ) -> Result<(), Box<dyn Error + Send + Sync>>;
}
