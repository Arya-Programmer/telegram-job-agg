use std::sync::Arc;

use log::warn;

use crate::features::{
    job_processor::app::ports::{MessagePublisher, PortError},
    social::{
        app::{
            ports::SocialPublisher,
            use_cases::text::{TELEGRAM_CAPTION_LIMIT, truncate_utf16},
        },
        domain::SocialPost,
    },
};

/// TikTok does not allow private tools to post publicly to their owner's
/// account, so the admins get the files and upload them by hand.
pub struct TikTokPack {
    messages: Arc<dyn MessagePublisher>,
}

impl TikTokPack {
    pub fn new(messages: Arc<dyn MessagePublisher>) -> Self {
        Self { messages }
    }
}

#[async_trait::async_trait]
impl SocialPublisher for TikTokPack {
    fn name(&self) -> &'static str {
        "TikTok"
    }

    async fn publish(&self, post: &SocialPost) -> Result<String, PortError> {
        if post.tall_images.is_empty() {
            return Err("there are no images to send".into());
        }
        self.messages
            .send_files_to_admins(
                post.tall_images.clone(),
                &truncate_utf16(&post.caption, TELEGRAM_CAPTION_LIMIT),
            )
            .await?;

        // On its own as well, because that is easier to copy on a phone. The files
        // are already there, so a failure here must not cause them to be sent again.
        if let Err(e) = self.messages.send_to_admins(&post.caption).await {
            warn!("TikTok caption message failed: {e}");
            return Ok(
                "files are in the admin group, ready to upload by hand. The separate caption message failed"
                    .to_string(),
            );
        }
        Ok("files and caption are in the admin group, ready to upload by hand".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::social::app::use_cases::test_support::{FakeMessages, Sent};

    fn post(caption: &str) -> SocialPost {
        SocialPost {
            caption: caption.to_string(),
            feed_images: vec![b"feed".to_vec()],
            tall_images: vec![b"one".to_vec(), b"two".to_vec()],
        }
    }

    #[tokio::test]
    async fn sends_tall_images_and_a_copyable_caption() {
        let messages = Arc::new(FakeMessages::default());
        TikTokPack::new(messages.clone())
            .publish(&post("caption"))
            .await
            .unwrap();
        assert_eq!(
            messages.sent(),
            [
                Sent::AdminFiles(vec![b"one".to_vec(), b"two".to_vec()], "caption".into()),
                Sent::Admins("caption".into()),
            ]
        );
    }

    #[tokio::test]
    async fn long_caption_is_cut_only_under_the_files() {
        let messages = Arc::new(FakeMessages::default());
        let long = "ک".repeat(1500);
        TikTokPack::new(messages.clone())
            .publish(&post(&long))
            .await
            .unwrap();
        let sent = messages.sent();
        assert!(matches!(&sent[0], Sent::AdminFiles(_, c) if c.encode_utf16().count() == 1024));
        assert_eq!(sent[1], Sent::Admins(long));
    }

    #[tokio::test]
    async fn failures() {
        let no_files = Arc::new(FakeMessages {
            fail_photos: true,
            ..Default::default()
        });
        assert!(TikTokPack::new(no_files).publish(&post("x")).await.is_err());

        let no_text = Arc::new(FakeMessages {
            fail_texts: true,
            ..Default::default()
        });
        assert!(TikTokPack::new(no_text).publish(&post("x")).await.is_ok());
    }
}
