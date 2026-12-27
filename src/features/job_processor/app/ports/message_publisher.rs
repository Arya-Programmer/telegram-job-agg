use super::PortError;

/// Telegram, as the use cases see it. Every send returns the new message's id.
#[async_trait::async_trait]
pub trait MessagePublisher: Send + Sync {
    /// Post to our public channel. Fails if the channel cannot be reached.
    async fn post_to_channel(&self, text: &str) -> Result<i32, PortError>;
    async fn post_photo_to_channel(&self, jpeg: Vec<u8>, caption: &str) -> Result<i32, PortError>;
    async fn send_to_admins(&self, text: &str) -> Result<i32, PortError>;
    /// Sends the images as uncompressed files, so they can be saved and uploaded elsewhere.
    async fn send_files_to_admins(
        &self,
        jpegs: Vec<Vec<u8>>,
        caption: &str,
    ) -> Result<i32, PortError>;
    async fn react_in_admin_group(&self, message_id: i32, emoji: &str) -> Result<(), PortError>;
    async fn delete_from_admin_group(&self, message_id: i32) -> Result<(), PortError>;
}
