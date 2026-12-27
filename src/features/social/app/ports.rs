use crate::features::{
    job_processor::app::ports::PortError,
    social::domain::{Card, CardSize, SocialPost},
};

pub trait CardRenderer: Send + Sync {
    /// Returns a JPEG. CPU-bound: call it through `spawn_blocking`.
    fn render(&self, card: &Card, size: CardSize) -> Result<Vec<u8>, PortError>;
}

#[async_trait::async_trait]
pub trait SocialPublisher: Send + Sync {
    /// Shown to admins, for example "Instagram".
    fn name(&self) -> &'static str;
    /// Returns a short line for the admins, such as a link to the post.
    async fn publish(&self, post: &SocialPost) -> Result<String, PortError>;
}
